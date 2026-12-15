package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SponsorSessions
import academy.rawkode.dern.security.SecretInput
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import java.time.Duration
import java.util.concurrent.TimeUnit

/**
 * Devices & Sync: every destructive action runs only after its
 * confirmation and reports failures as messages; adding a device starts
 * only behind the re-authentication dialog, polls every 500 ms, copies its
 * ticket as a secret, refuses an approval after a lock and ends on every
 * lock.
 */
@RunWith(AndroidJUnit4::class)
class DevicesViewModelTest {
    private val backend = FakeDevicesBackend()
    private val clipboard = FakeClipboard()
    private val lock = FakeLockController()
    private val approvals = PendingApprovals(lock)
    private val rust = FakeSponsorRust(approvals)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val sponsors = SponsorSessions(rust, approvals, lock, scope)
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    @After
    fun tearDown() {
        owner.viewModelStore.clear()
        scope.cancel()
    }

    private fun viewModel(): DevicesViewModel {
        val model = ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { DevicesViewModel(backend, sponsors, clipboard) } },
        )[DevicesViewModel::class]
        idle()
        return model
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    /** Runs the main looper, moving its clock in poll steps, until [condition] holds. */
    private fun settle(condition: () -> Boolean) {
        repeat(400) {
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100))
            if (condition()) return
            Thread.sleep(5)
        }
        error("the screen never settled")
    }

    /** The mutating backend calls, in order. */
    private fun mutations(): List<String> = backend.calls.filter { call ->
        listOf(
            "manageRecoveryPasskey", "replacePasskeys", "revokeDeviceWithPasskey", "dropPendingWrite",
            "resolveVaultConflict", "unshareVault", "rotateVault", "sweepVault",
        ).any { call.startsWith(it) }
    }

    private fun DevicesViewModel.withRecovery(): DevicesViewModel {
        loadRecovery()
        idle()
        assertNotNull(state.value.recovery)
        return this
    }

    // ── Confirmations ───────────────────────────────────────────────────────

    @Test
    fun everyDestructiveActionWaitsForItsConfirmation() {
        val model = viewModel().withRecovery()
        val state = model.state.value
        val conflict = state.conflicts.single()
        val member = state.members.single { !it.me }
        val requests: List<Pair<String, () -> Unit>> = listOf(
            "manageRecoveryPasskey:ADD:revision-1:null" to { model.requestAddRecoveryPasskey() },
            "manageRecoveryPasskey:REPLACE:revision-1:handle-aaaaaaaaaaaa" to {
                model.requestReplaceRecoveryPasskey("handle-aaaaaaaaaaaa")
            },
            "manageRecoveryPasskey:REMOVE:revision-1:handle-bbbbbbbbbbbb" to {
                model.requestRemoveRecoveryPasskey("handle-bbbbbbbbbbbb")
            },
            "revokeDeviceWithPasskey:device-2" to { model.requestRevokeDevice(backend.devices[1]) },
            "dropPendingWrite:write-1" to { model.requestDiscardPendingWrite(backend.write) },
            "resolveVaultConflict:item-2:digest-b" to { model.requestPromoteBranch(conflict, conflict.branches[1]) },
            "unshareVault:did:plc:friend" to { model.requestRemoveMember(member) },
            "rotateVault:at:space/vault-1" to { model.requestRotateVaultKey() },
            "sweepVault:at:space/vault-1" to { model.requestSweepVault() },
        )
        for ((expected, request) in requests) {
            backend.calls.clear()
            // Asked, then dismissed: nothing runs.
            request()
            idle()
            assertNotNull("$expected asks first", model.state.value.confirmation)
            assertEquals(emptyList<String>(), mutations())
            model.dismissConfirmation()
            idle()
            assertEquals(emptyList<String>(), mutations())
            // Asked, then confirmed: it runs once.
            request()
            idle()
            model.confirm()
            idle()
            assertEquals(expected, mutations().first())
            assertNull(model.state.value.confirmation)
            // The recovery set is reloaded after each change; keep one to act on.
            if (model.state.value.recovery == null) model.withRecovery()
        }
    }

    @Test
    fun replacingEveryRecoveryCredentialWaitsForItsConfirmationAndTheCount() {
        val model = viewModel()
        model.requestReplaceAllRecoveryPasskeys()
        idle()
        assertEquals(Confirmation.ReplaceAllRecoveryPasskeys, model.state.value.confirmation)
        // The generic confirm does not choose a count for the user.
        model.confirm()
        idle()
        assertEquals(emptyList<String>(), mutations())
        model.confirmReplaceAll(2)
        idle()
        assertEquals(listOf("replacePasskeys:2"), mutations())
        assertEquals(DevicesViewModel.REPLACED_ALL_TEXT, model.state.value.message)
    }

    @Test
    fun aRevocationThatWouldRevokeThisDeviceCannotBeConfirmed() {
        backend.preview = RevokePreview("device-2", "Tablet", emptyList(), wouldRevokeThisDevice = true)
        val model = viewModel()
        model.requestRevokeDevice(backend.devices[1])
        idle()
        val confirmation = model.state.value.confirmation as Confirmation.RevokeDevice
        assertTrue(confirmation.preview.wouldRevokeThisDevice)
        model.confirm()
        idle()
        assertEquals(emptyList<String>(), mutations())
    }

    @Test
    fun thisDeviceAndTheLastRecoveryPasskeyCannotBeAskedFor() {
        backend.recovery = backend.recovery.copy(handles = listOf("handle-only-one-left"))
        val model = viewModel().withRecovery()
        model.requestRemoveRecoveryPasskey("handle-only-one-left")
        model.requestRevokeDevice(backend.devices[0])
        model.requestRemoveMember(backend.me)
        idle()
        assertNull(model.state.value.confirmation)
        assertFalse(backend.calls.any { it.startsWith("previewRevokeDevice") })
    }

    @Test
    fun everyConfirmedActionReportsItsFailureInsteadOfCrashing() {
        val model = viewModel().withRecovery()
        val conflict = model.state.value.conflicts.single()
        val cases: List<Pair<String, () -> Unit>> = listOf(
            "revokeDeviceWithPasskey" to { model.requestRevokeDevice(backend.devices[1]) },
            "dropPendingWrite" to { model.requestDiscardPendingWrite(backend.write) },
            "resolveVaultConflict" to { model.requestPromoteBranch(conflict, conflict.branches[0]) },
            "unshareVault" to { model.requestRemoveMember(backend.member) },
            "rotateVault" to { model.requestRotateVaultKey() },
            "sweepVault" to { model.requestSweepVault() },
            "manageRecoveryPasskey" to { model.requestAddRecoveryPasskey() },
        )
        for ((call, request) in cases) {
            backend.failures.clear()
            backend.failures[call] = DernFailure.Failed("the PDS refused")
            model.dismissMessage()
            if (model.state.value.recovery == null) {
                backend.failures.remove("recoveryPasskeys")
                model.withRecovery()
            }
            request()
            idle()
            model.confirm()
            idle()
            val message = model.state.value.message
            assertNotNull("$call reports its failure", message)
            assertTrue("$call: $message", message!!.contains("the PDS refused"))
            assertFalse(model.state.value.busy)
        }
        // A failure that is not a DernFailure becomes the generic text, never its own message.
        backend.failures.clear()
        backend.failures["rotateVault"] = IllegalStateException("internal detail")
        model.requestRotateVaultKey()
        idle()
        model.confirm()
        idle()
        assertEquals(DevicesViewModel.GENERIC_TEXT, model.state.value.message)
    }

    @Test
    fun anUnconfirmedRecoveryChangeDropsTheOldSet() {
        val model = viewModel().withRecovery()
        backend.failures["manageRecoveryPasskey"] = DernFailure.Failed("passkey cancelled")
        model.requestReplaceRecoveryPasskey("handle-aaaaaaaaaaaa")
        idle()
        model.confirm()
        idle()
        assertNull(model.state.value.recovery)
        assertTrue(model.state.value.message!!.startsWith(DevicesViewModel.CHANGE_UNCONFIRMED_TEXT))
    }

    @Test
    fun aRotatingRecoveryChangeHidesTheOldFingerprintAndShowsTheNewOne() {
        backend.trustAnchors = ArrayDeque(listOf("anchor-old", "anchor-new"))
        val model = viewModel().withRecovery()
        assertEquals("anchor-old", model.state.value.trustAnchor)
        model.requestRemoveRecoveryPasskey("handle-bbbbbbbbbbbb")
        idle()
        model.confirm()
        idle()
        assertEquals("anchor-new", model.state.value.trustAnchor)
        val calls = backend.calls
        assertTrue(calls.indexOf("manageRecoveryPasskey:REMOVE:revision-1:handle-bbbbbbbbbbbb") < calls.lastIndexOf("trustAnchor"))
        assertEquals(recoveryUpdatedNotice(emptyList()), model.state.value.message)
    }

    @Test
    fun aRotationWhoseNewFingerprintCannotBeReadIsUnconfirmed() {
        val model = viewModel().withRecovery()
        backend.failures["trustAnchor"] = DernFailure.Failed("offline")
        model.requestReplaceRecoveryPasskey("handle-aaaaaaaaaaaa")
        idle()
        model.confirm()
        idle()
        assertNull(model.state.value.trustAnchor)
        assertNull(model.state.value.recovery)
        assertTrue(model.state.value.message!!.contains(DevicesViewModel.ACCOUNT_UNCONFIRMED_TEXT))
    }

    @Test
    fun testingAPasskeyNeedsNoConfirmationAndMarksIt() {
        val model = viewModel().withRecovery()
        model.testRecoveryPasskey()
        idle()
        assertNull(model.state.value.confirmation)
        assertEquals("handle-aaaaaaaaaaaa", model.state.value.testedPasskey)
    }

    @Test
    fun conflictsKeepNoFieldValueOrNotes() {
        val model = viewModel()
        val shown = model.state.value.toString() + model.state.value.conflicts.toString()
        assertFalse(shown.contains("hunter2"))
        assertFalse(shown.contains("secret notes"))
        assertEquals(listOf("digest-a", "digest-b"), model.state.value.conflicts.single().branches.map { it.digestHex })
    }

    // ── Adding a device ─────────────────────────────────────────────────────

    private fun startAddingADevice(model: DevicesViewModel, ticket: String? = null) {
        model.openAddDevice()
        model.continueAddDevice(ticket)
        idle()
        assertEquals(ReauthenticationPrompt(passphraseRequired = true), model.state.value.reauthentication)
        model.startAddDevice(SecretInput.adopt("correct horse".toCharArray()))
        idle()
    }

    @Test
    fun startingWithoutTheReauthenticationDialogIsImpossible() {
        val model = viewModel()
        val passphrase = SecretInput.adopt("correct horse".toCharArray())
        model.startAddDevice(passphrase)
        idle()
        assertTrue(passphrase.isWiped)
        assertNull(model.state.value.sponsor)
        assertEquals(emptyList<String?>(), rust.started.toList())
        assertNull(sponsors.let { kotlinx.coroutines.runBlocking { it.live() } })
    }

    @Test
    fun theDeviceKeyMethodAsksForNoPassphrase() {
        backend.method = ReauthenticationMethod.DeviceKey
        val model = viewModel()
        model.openAddDevice()
        model.continueAddDevice(null)
        idle()
        assertEquals(ReauthenticationPrompt(passphraseRequired = false), model.state.value.reauthentication)
        model.cancelReauthentication()
        idle()
        assertNull(model.state.value.reauthentication)
        assertEquals(emptyList<String?>(), rust.started.toList())
    }

    @Test
    fun aGeneratedTicketIsShownAsRustsQrCodeAndCopiedAsASecret() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        val sponsor = model.state.value.sponsor!!
        assertEquals("dernpair:shown-ticket", sponsor.ticket)
        assertEquals(backend.qr, sponsor.qr)
        assertTrue("qrMatrix:dernpair:shown-ticket" in backend.calls)
        assertEquals("314159", sponsor.code)
        assertEquals("Laptop", sponsor.peerName)
        assertFalse(sponsor.toString().contains("dernpair"))
        // The re-authentication ran in the session with the typed passphrase, which is wiped.
        assertTrue(rust.passphrases.single()!!.isWiped)

        model.copyTicket()
        idle()
        settle { clipboard.copies.isNotEmpty() }
        assertEquals(listOf("secret:PAIRING_TICKET:dernpair:shown-ticket"), clipboard.copies.toList())
    }

    @Test
    fun aMatchingCodeIsApprovedAndTheDeviceAdded() {
        val model = viewModel()
        startAddingADevice(model, ticket = "  dernpair:pasted  ")
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        assertNull(model.state.value.sponsor!!.ticket)
        assertEquals(listOf<String?>("dernpair:pasted"), rust.started.toList())
        model.approveNewDevice()
        settle { model.state.value.sponsor == null && !model.state.value.busy }
        assertEquals(true, rust.answers.poll(5, TimeUnit.SECONDS))
        assertTrue(model.state.value.message!!.startsWith("Added Laptop"))
    }

    @Test
    fun anApprovalAfterALockIsRefused() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        // The epoch moved; the screen has not polled since.
        lock.epoch.value += 1
        model.approveNewDevice()
        settle { model.state.value.sponsor == null && !model.state.value.busy }
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(DernFailure.Locked().userMessage, model.state.value.message)
    }

    @Test
    fun theSessionIsCancelledOnLockAndThePollNoticesIt() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        lock.lockNow(LockReason.EXPLICIT)
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        settle { model.state.value.sponsor == null }
        assertNull(kotlinx.coroutines.runBlocking { sponsors.live() })
    }

    @Test
    fun theSessionEndsWhenRustReportsLockedAtTheNextPoll() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        rust.status = academy.rawkode.dern.core.DeviceStatus.LOCKED
        settle { model.state.value.sponsor == null }
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
    }

    @Test
    fun aRejectedCodeAddsNothing() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        model.rejectNewDevice()
        idle()
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertNull(model.state.value.sponsor)
        assertEquals(DevicesViewModel.REJECTED_TEXT, model.state.value.message)
    }

    @Test
    fun leavingTheScreenCancelsTheSession() {
        val model = viewModel()
        startAddingADevice(model)
        settle { model.state.value.sponsor?.phase == SponsorPhase.AwaitingApproval }
        owner.viewModelStore.clear()
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertNull(kotlinx.coroutines.runBlocking { sponsors.live() })
    }

    @Test
    fun thePollRunsEveryFiveHundredMilliseconds() {
        assertEquals(500L, DevicesViewModel.POLL_INTERVAL.inWholeMilliseconds)
    }
}

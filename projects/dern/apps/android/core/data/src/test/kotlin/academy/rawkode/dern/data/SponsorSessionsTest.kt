package academy.rawkode.dern.data

import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.time.Duration.Companion.seconds

/**
 * The sponsor side of adding a device, ported from the Flutter
 * dispatcher's `liveSponsor` and `PendingSponsorSession`: an approval after
 * a lock is refused, every lock cancels the session, and no session starts
 * without a fresh re-authentication.
 */
class SponsorSessionsTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val lock = FakeLockController(Recorder())
    private val approvals = PendingApprovals(lock, timeout = 10.seconds)

    private val device = DeviceSummary(
        id = "device-2",
        name = "Laptop",
        kind = "full",
        thisDevice = false,
        issuerId = "device-1",
        issuerName = "Phone",
        revoked = false,
    )

    /**
     * Plays Rust's part: shows a ticket, then blocks a worker thread on the
     * approval as `drive_sponsor` does, and adds the device only when the
     * approval came back true.
     */
    private inner class FakeRust : SponsorBackend {
        var status = DeviceStatus.UNLOCKED
        val answers = LinkedBlockingQueue<Boolean>()
        val calls = mutableListOf<String?>()
        var passphrase: SecretInput? = null

        override suspend fun status(): DeviceStatus = status

        override suspend fun addDevice(
            passphrase: SecretInput?,
            ticket: String?,
            onStarted: (shownTicket: String?) -> Unit,
        ): DeviceSummary {
            this.passphrase = passphrase
            passphrase?.wipe()
            calls += ticket
            onStarted(if (ticket == null) "dernpair:generated" else null)
            // Blocks a worker thread, as Rust's callback thread blocks; a
            // cancelled call still waits for the answer, which the lock or
            // the cancellation gives at once.
            val approved = withContext(Dispatchers.IO) {
                approvals.request(ApprovalPrompt("424242", peerName = "Laptop", peerKind = "full"))
                    .also { answers += it }
            }
            if (!approved) throw DernFailure.Failed("pairing rejected")
            return device
        }
    }

    private val rust = FakeRust()
    private val sessions = SponsorSessions(rust, approvals, lock, scope)

    @After
    fun stop() = scope.cancel()

    private fun awaitState(session: SponsorSession, predicate: (SponsorState) -> Boolean): SponsorState {
        repeat(1_000) {
            val state = session.state.value
            if (predicate(state)) return state
            Thread.sleep(2)
        }
        error("the session never reached the state; it is ${session.state.value}")
    }

    private fun awaitApproval(session: SponsorSession): SponsorState.AwaitingApproval =
        awaitState(session) { it is SponsorState.AwaitingApproval } as SponsorState.AwaitingApproval

    @Test
    fun aGeneratedTicketIsShownThenTheCodesOfTheNewDevice() {
        val session = sessions.start(passphrase = null, ticket = null)
        val waiting = awaitApproval(session)
        assertEquals("dernpair:generated", waiting.ticket)
        assertEquals("Laptop", waiting.peerName)
        assertEquals("full", waiting.peerKind)
        assertEquals("424242", waiting.code)
        assertFalse(waiting.toString().contains("dernpair"))
    }

    @Test
    fun aMatchingApprovalAddsTheDevice() = runBlocking {
        val session = sessions.start(passphrase = null, ticket = "  dernpair:pasted  ")
        awaitApproval(session)
        val added = withTimeout(5_000) { sessions.approve(session) }
        assertSame(device, added)
        assertEquals(true, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(listOf<String?>("dernpair:pasted"), rust.calls)
        assertTrue(session.state.value is SponsorState.Added)
        assertNull(sessions.live())
    }

    @Test
    fun anApprovalAfterALockIsRefused() = runBlocking {
        val session = sessions.start(passphrase = null, ticket = null)
        awaitApproval(session)
        // The epoch alone moved: the guard must not wait for the lock hooks.
        lock.epoch.value += 1
        try {
            sessions.approve(session)
            fail("an approval after a lock must be refused")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(SponsorState.Cancelled, session.state.value)
        assertNull(sessions.live())
    }

    @Test
    fun anApprovalWhileRustReportsLockedIsRefused() = runBlocking {
        val session = sessions.start(passphrase = null, ticket = null)
        awaitApproval(session)
        // Rust locked and its listener has not run yet: the epoch is unchanged.
        rust.status = DeviceStatus.LOCKED
        try {
            sessions.approve(session)
            fail("an approval while Rust reports locked must be refused")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(SponsorState.Cancelled, session.state.value)
    }

    @Test
    fun everyLockCancelsTheSession() = runBlocking {
        val session = sessions.start(passphrase = null, ticket = null)
        awaitApproval(session)
        lock.lockNow(LockReason.OS_LOCKED)
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(SponsorState.Cancelled, session.state.value)
        assertTrue(session.job!!.isCancelled)
        assertNull(sessions.live())
    }

    @Test
    fun theLockHookAloneCancelsASessionStillWaitingForTheNewDevice() {
        val gate = CompletableDeferred<DeviceSummary>()
        val waiting = object : SponsorBackend {
            override suspend fun status() = DeviceStatus.UNLOCKED
            override suspend fun addDevice(
                passphrase: SecretInput?,
                ticket: String?,
                onStarted: (shownTicket: String?) -> Unit,
            ): DeviceSummary {
                onStarted("dernpair:generated")
                return gate.await()
            }
        }
        val session = SponsorSessions(waiting, approvals, lock, scope).start(passphrase = null, ticket = null)
        awaitState(session) { it is SponsorState.WaitingForPeer }
        lock.lockHooks.runAll { it.run() }
        awaitState(session) { it == SponsorState.Cancelled }
        repeat(500) { if (session.job!!.isCompleted) return@repeat else Thread.sleep(2) }
        assertTrue(session.job!!.isCancelled)
    }

    @Test
    fun aRejectionRefusesTheNewDevice() = runBlocking {
        val session = sessions.start(passphrase = null, ticket = null)
        awaitApproval(session)
        sessions.reject(session)
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(SponsorState.Rejected, session.state.value)
        assertNull(sessions.live())
    }

    @Test
    fun aNewSessionCancelsThePreviousOne() = runBlocking {
        val first = sessions.start(passphrase = null, ticket = null)
        awaitApproval(first)
        val second = sessions.start(passphrase = null, ticket = null)
        assertEquals(false, rust.answers.poll(5, TimeUnit.SECONDS))
        assertEquals(SponsorState.Cancelled, first.state.value)
        assertSame(second, sessions.live())
        sessions.cancel()
    }

    @Test
    fun aLockWhileReauthenticatingCancelsTheSessionAndWipesItsPassphrase() {
        val passphrase = SecretInput.adopt("correct horse".toCharArray())
        val gate = CompletableDeferred<Unit>()
        val blockedScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val backend = object : SponsorBackend {
            override suspend fun status() = DeviceStatus.UNLOCKED
            override suspend fun addDevice(
                passphrase: SecretInput?,
                ticket: String?,
                onStarted: (shownTicket: String?) -> Unit,
            ): DeviceSummary {
                gate.await()
                error("never reached")
            }
        }
        val local = SponsorSessions(backend, approvals, lock, blockedScope)
        val session = local.start(passphrase, ticket = null)
        lock.lockNow(LockReason.EXPLICIT)
        awaitState(session) { it == SponsorState.Cancelled }
        repeat(500) { if (passphrase.isWiped) return@repeat else Thread.sleep(2) }
        assertTrue(passphrase.isWiped)
        blockedScope.cancel()
    }

    // ── RepositorySponsorBackend: no add-device without a fresh Rust ticket ──

    private class UnusedDeviceKeys : DeviceKeyVault {
        override val stored = false
        override val available = false
        override val strongBiometricAvailable = false
        override val biometricOnly = false
        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")
        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray = error("not used")
        override fun deleteStoredKey() = Unit
    }

    private class UnusedPresence : PresenceSigner {
        override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey = error("not used")
        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray =
            error("not used")
    }

    private val issuedTicket = byteArrayOf(9, 8, 7, 6)

    private fun repositoryBackend(
        fakes: Fakes,
    ): SponsorBackend {
        val repository = fakes.repository(Dispatchers.Unconfined)
        return RepositorySponsorBackend(repository, ProtectionProvider(UnusedDeviceKeys(), UnusedPresence(), repository))
    }

    @Test
    fun addingADeviceReauthenticatesForAddDeviceFirstAndPassesRustsTicket() = runBlocking {
        var challengeScope: ReauthScope? = null
        var passedTicket: ByteArray? = null
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "unlockMethod" to { _ -> UnlockMethod.PASSPHRASE },
                "beginReauth" to { args ->
                    challengeScope = args[0] as ReauthScope
                    ReauthChallenge(ByteArray(32), ReauthScope.ADD_DEVICE, "did:plc:example", ByteArray(8), false, 60u)
                },
                "completeReauth" to { _ -> ReauthTicket(issuedTicket.copyOf(), ReauthScope.ADD_DEVICE) },
                "addDeviceWithReauth" to { args ->
                    passedTicket = (args[0] as ReauthTicket).id.copyOf()
                    device
                },
            ),
        )
        val passphrase = SecretInput.adopt("correct horse".toCharArray())
        val added = repositoryBackend(fakes).addDevice(passphrase, "dernpair:pasted") {}
        assertSame(device, added)
        assertEquals(ReauthScope.ADD_DEVICE, challengeScope)
        assertArrayEquals(issuedTicket, passedTicket)
        val calls = fakes.recorder.clientNames()
        assertTrue(calls.indexOf("completeReauth") < calls.indexOf("addDeviceWithReauth"))
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun aFailedReauthenticationNeverStartsAddingADevice() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "unlockMethod" to { _ -> UnlockMethod.PASSPHRASE },
                "completeReauth" to { _ -> throw academy.rawkode.dern.core.DernException.Failed("wrong passphrase") },
            ),
        )
        val session = SponsorSessions(repositoryBackend(fakes), approvals, lock, scope)
            .start(SecretInput.adopt("wrong".toCharArray()), ticket = null)
        val failed = awaitState(session) { it.isFinished }
        assertEquals(SponsorState.Failed("wrong passphrase"), failed)
        assertFalse("addDeviceWithReauth" in fakes.recorder.clientNames())
    }

    @Test
    fun withoutAPassphraseOrDeviceKeyNoTicketIsAskedFor() {
        val fakes = Fakes(clientBehaviour = mapOf("unlockMethod" to { _ -> UnlockMethod.PASSPHRASE }))
        val session = SponsorSessions(repositoryBackend(fakes), approvals, lock, scope).start(passphrase = null, ticket = null)
        assertTrue(awaitState(session) { it.isFinished } is SponsorState.Failed)
        val calls = fakes.recorder.clientNames()
        assertFalse("beginReauth" in calls)
        assertFalse("addDeviceWithReauth" in calls)
    }
}

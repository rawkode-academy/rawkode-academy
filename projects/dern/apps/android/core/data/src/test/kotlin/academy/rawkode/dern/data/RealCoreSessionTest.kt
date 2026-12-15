package academy.rawkode.dern.data

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.autofill.unlockFromSheet
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionPolicy
import academy.rawkode.dern.core.SessionProcess
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Collections
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Session adoption against the real core: a `DernClient.withSession` from
 * the host build of dern-mobile on an enrolled device that unlocks offline
 * (the `enrolled_keyring` example writes it, sealed with the device key
 * `[7; 32]`). The lock listener runs the app's fan-out: the epoch first,
 * then the lock hooks. Rust's own tests move a fake clock; these use the
 * real one, so they only wait where the acceptance needs real time to pass.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreSessionTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val reasons: MutableList<LockReason> = Collections.synchronizedList(mutableListOf())
    private val lock = ListenerLockController()
    private val worker = Executors.newSingleThreadExecutor()

    /** The app's lock state, wired to Rust's lock listener as DernApplication wires it. */
    private inner class ListenerLockController : LockController {
        val epoch = MutableStateFlow(0L)
        val hooks = LockHooks { name -> fail("the lock hook $name failed") }
        override val lockEpoch: StateFlow<Long> = epoch
        override val screenCaptureAllowed = MutableStateFlow(false)
        override fun allowScreenCapture(allowed: Boolean) {}
        override fun lockNow(reason: LockReason) = runBlocking { client.lockWithReason(reason) }
        override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = hooks.register(stage, name, hook)
        override fun onUnlocked(origin: UnlockOrigin) {}
        override fun onAccountReset() {}

        fun onLocked(reason: LockReason) {
            epoch.value += 1
            hooks.runAll { it.run() }
            reasons += reason
        }
    }

    /** The device key the fixture sealed the keyring with. */
    private fun deviceKey() = Protection.DeviceKey(ByteArray(32) { 7 })

    @Before
    fun enrol() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
        val fixture = File(System.getProperty("dern.enrolledKeyring").orEmpty())
        assertTrue("build the enrolled_keyring example with scripts/android.sh: missing $fixture", fixture.canExecute())
        val directory = home.newFolder("dern")
        val process = ProcessBuilder(fixture.path, directory.path).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        assertEquals(output, 0, process.waitFor())
        client = runBlocking {
            DernClient.withSession(directory.path, SessionConfiguration(null, SessionProcess.APP))
        }
        client.registerLockListener(
            object : LockListener {
                override fun onLocked(reason: LockReason) = lock.onLocked(reason)
            },
        )
    }

    @After
    fun closeClient() {
        worker.shutdownNow()
        client.close()
    }

    private fun repository(): Pair<DernRepository, Fakes> {
        val fakes = Fakes()
        val repository = DernRepository(
            handle = { client },
            lock = lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = fakes.deviceKeys,
            signIn = fakes.signIn,
            recovery = fakes.recovery,
            approvals = PendingApprovals(lock),
            io = Dispatchers.IO,
        )
        return repository to fakes
    }

    /** A Keystore that hands back the fixture's device key after a (pretend) prompt. */
    private class FixtureVault : DeviceKeyVault {
        override val stored = true
        override val available = true
        override val strongBiometricAvailable = true
        override val biometricOnly = false
        val prompts = mutableListOf<UnlockPurpose>()

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            return ByteArray(32) { 7 }
        }

        override fun deleteStoredKey() {}
    }

    /** A software P-256 presence key, made on first use as the Keystore would make it. */
    private class FixturePresenceSigner : PresenceSigner {
        private val keyPair: KeyPair = KeyPairGenerator.getInstance("EC")
            .apply { initialize(ECGenParameterSpec("secp256r1")) }
            .generateKeyPair()
        private var created = true
        val prompts = mutableListOf<UnlockPurpose>()

        override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey =
            PresencePublicKey(keyPair.public.encoded, created).also { created = false }

        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
            prompts += purpose
            return Signature.getInstance("SHA256withECDSA").run {
                initSign(keyPair.private)
                update(message)
                sign()
            }
        }
    }

    /** Sets [policy] with a fresh [ReauthenticationScope.LoosenPolicy] ticket from Rust. */
    private fun loosen(repository: DernRepository, policy: SessionPolicy): SessionPolicy = runBlocking {
        ProtectionProvider(FixtureVault(), FixturePresenceSigner(), repository)
            .withReauthentication(ReauthenticationScope.LoosenPolicy, null) { ticket ->
                repository.setSessionPolicy(policy, ticket)
            }
    }

    private fun state() = runBlocking { client.sessionState() }

    @Test
    fun theDefaultIsFiveMinutesIdleAndNoBackgroundGrace() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }

        assertEquals(SessionPolicy(300uL, 0uL), runBlocking { repository.sessionPolicy() })
        assertEquals(300uL, runBlocking { repository.sessionPolicyLimits() }.defaultIdleTtlSecs)
        val remaining = state().idleRemainingSecs
        assertNotNull(remaining)
        assertTrue("$remaining", remaining!! in 299uL..300uL)
    }

    @Test
    fun theBackgroundLockIsNeverLaterThanFiveMinutesEvenWithAHalfHourIdleTimeout() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        val signer = FixturePresenceSigner()
        val settings = SessionPolicySettings(repository, ProtectionProvider(FixtureVault(), signer, repository))
        runBlocking { settings.setIdleTimeout(1800uL, null) }
        assertEquals(SessionPolicy(1800uL, 0uL), runBlocking { repository.sessionPolicy() })
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), signer.prompts)

        runBlocking { client.appBackgrounded() }

        // The grace stays 0: the lock is immediate, well inside 300 s.
        assertEquals(DeviceStatus.LOCKED, state().status)
        assertEquals(listOf(LockReason.BACKGROUND), reasons.toList())
        assertEquals(1L, lock.epoch.value)
    }

    @Test
    fun keepingUnlockedInBackgroundIsRustsPolicyAndTurnsOnOnlyWithATicket() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        val signer = FixturePresenceSigner()
        val settings = SessionPolicySettings(repository, ProtectionProvider(FixtureVault(), signer, repository))

        // Rust refuses a grace without the LOOSEN_POLICY ticket.
        try {
            runBlocking { repository.setSessionPolicy(SessionPolicy(300uL, 300uL), null) }
            fail("expected Rust to refuse a background grace without re-authentication")
        } catch (_: DernFailure) {
            // Refused.
        }
        assertEquals(SessionPolicy(300uL, 0uL), runBlocking { repository.sessionPolicy() })

        val stored = runBlocking { settings.setKeepUnlockedInBackground(true, null) }
        assertEquals(SessionPolicy(300uL, 300uL), stored)
        assertEquals(stored, runBlocking { repository.sessionPolicy() })
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), signer.prompts)

        runBlocking { client.appBackgrounded() }
        assertEquals("kept unlocked in the background", DeviceStatus.UNLOCKED, state().status)
        runBlocking { client.appForegrounded() }

        // Off needs no proof.
        assertEquals(SessionPolicy(300uL, 0uL), runBlocking { settings.setKeepUnlockedInBackground(false, null) })
        assertEquals(1, signer.prompts.size)
        runBlocking { client.appBackgrounded() }
        assertEquals(DeviceStatus.LOCKED, state().status)
    }

    @Test
    fun theOptInGraceIsCountedFromBackgroundingAndCappedAtFiveMinutesHere() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        loosen(repository, SessionPolicy(1800uL, 300uL))

        runBlocking { client.appBackgrounded() }

        val remaining = state().idleRemainingSecs
        assertNotNull(remaining)
        assertTrue("$remaining", remaining!! <= 300uL)
    }

    @Test
    fun aBackgroundTripDoesNotExtendTheDeadline() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        loosen(repository, SessionPolicy(300uL, 300uL))
        val deadline = state().nextWakeBootSecs
        assertNotNull(deadline)

        Thread.sleep(1_500)
        runBlocking {
            client.appBackgrounded()
            client.appForegrounded()
        }

        val after = state()
        assertEquals(DeviceStatus.UNLOCKED, after.status)
        assertEquals(deadline, after.nextWakeBootSecs)
    }

    @Test
    fun aSheetUnlockArmsTheBackgroundDeadlineAndSheetActivityNeverExtendsIt() {
        runBlocking { unlockFromSheet(client, deviceKey()) }
        val deadline = state().nextWakeBootSecs
        assertNotNull("an extension unlock arms a deadline at once", deadline)

        Thread.sleep(1_500)
        // What a sheet would report if it reported anything: it moves nothing.
        runBlocking { client.recordActivity() }
        assertEquals(deadline, state().nextWakeBootSecs)

        // The main app does not take the sheet's session over under the default grace of 0.
        runBlocking { client.appForegrounded() }
        assertEquals(DeviceStatus.LOCKED, state().status)
        assertEquals(listOf(LockReason.BACKGROUND), reasons.toList())
    }

    @Test
    fun mainAppActivityExtendsTheDeadline() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        val deadline = state().nextWakeBootSecs!!

        Thread.sleep(1_500)
        runBlocking { client.recordActivity() }

        assertTrue(state().nextWakeBootSecs!! > deadline)
    }

    @Test
    fun afterTheDeadlineTheNextRepositoryCallIsLockedWithoutAnyAlarm() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }
        // Tightening needs no re-authentication; 30 s is Rust's floor.
        assertEquals(30uL, runBlocking { repository.setSessionPolicy(SessionPolicy(30uL, 0uL), null) }.idleTtlSecs)

        Thread.sleep(31_000)

        try {
            runBlocking { repository.account() }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
            assertEquals(listOf(LockReason.IDLE), reasons.toList())
            assertEquals(1L, lock.epoch.value)
        }
    }

    @Test
    fun raisingTheTimeoutWithoutReauthenticationIsRefusedByRust() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }

        try {
            runBlocking { repository.setSessionPolicy(SessionPolicy(1800uL, 0uL), null) }
            fail("expected a refusal")
        } catch (_: DernFailure.Failed) {
            // Rust's own check, whatever the client does.
        }

        assertEquals(SessionPolicy(300uL, 0uL), runBlocking { repository.sessionPolicy() })
    }

    @Test
    fun aLockResolvesAPendingApprovalAsRefusedAndEndsTheSignIn() {
        val (repository, _) = repository()
        val signInEnded = mutableListOf<String>()
        lock.registerLockHook(LockStage.SignIn, "sign-in") { signInEnded += "ended" }
        val answer = worker.submit<Boolean> { repository.approvals.request(ApprovalPrompt("123456")) }
        var waited = 0
        while (repository.approvals.current.value == null && waited++ < 2_500) Thread.sleep(2)
        assertNotNull(repository.approvals.current.value)

        runBlocking { client.lockWithReason(LockReason.EXPLICIT) }

        assertFalse(answer.get(5, TimeUnit.SECONDS))
        assertEquals(listOf("ended"), signInEnded)
        assertEquals(listOf(LockReason.EXPLICIT), reasons.toList())
    }

    @Test
    fun theRepositorysLockGoesThroughRustAndTheListener() {
        val (repository, _) = repository()
        runBlocking { repository.unlock(deviceKey()) }

        runBlocking { repository.lock() }

        assertEquals(DeviceStatus.LOCKED, state().status)
        assertEquals(listOf(LockReason.EXPLICIT), reasons.toList())
        assertEquals(1L, lock.epoch.value)
        assertEquals(UnlockMethod.DEVICE_KEY, runBlocking { repository.unlockMethod() })
    }
}

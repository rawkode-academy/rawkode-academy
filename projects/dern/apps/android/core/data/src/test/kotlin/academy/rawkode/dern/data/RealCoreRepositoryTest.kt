package academy.rawkode.dern.data

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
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
import java.util.Collections

/**
 * The repository against the real core: a `DernClient.withSession` from
 * the host build of dern-mobile, in a temporary directory, under
 * Robolectric (the generated bindings need `android.os.Build`). The lock
 * listener Rust calls on every lock bumps the epoch first, as the app's
 * fan-out does.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreRepositoryTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val listenerReasons: MutableList<LockReason> = Collections.synchronizedList(mutableListOf())

    /** The app's lock state: Rust's listener bumps the epoch, and locking goes through Rust. */
    private inner class RustLockController(private val wired: Boolean) : LockController {
        val epoch = MutableStateFlow(0L)
        override val lockEpoch: StateFlow<Long> = epoch
        override val screenCaptureAllowed = MutableStateFlow(false)
        override fun allowScreenCapture(allowed: Boolean) {}
        val hooks = LockHooks()
        override fun lockNow(reason: LockReason) = runBlocking { client.lockWithReason(reason) }
        override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = hooks.register(stage, name, hook)
        override fun onUnlocked(origin: UnlockOrigin) {}
        override fun onAccountReset() {}

        fun onLocked(reason: LockReason) {
            if (wired) {
                epoch.value += 1
                hooks.runAll { it.run() }
            }
            listenerReasons += reason
        }
    }

    private var controller: RustLockController? = null

    @Before
    fun createClient() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
        client = runBlocking {
            DernClient.withSession(home.newFolder("dern").path, SessionConfiguration(null, SessionProcess.APP))
        }
        client.registerLockListener(
            object : LockListener {
                override fun onLocked(reason: LockReason) {
                    controller?.onLocked(reason)
                }
            },
        )
    }

    @After
    fun closeClient() {
        client.close()
    }

    private fun repository(client: DernClientInterface, wired: Boolean = true): Pair<DernRepository, RustLockController> {
        val lock = RustLockController(wired).also { controller = it }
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
        return repository to lock
    }

    /** A client that holds the call open while [duringCall] runs, as a slow PDS would. */
    private class SlowClient(
        private val real: DernClient,
        private val duringCall: suspend () -> ItemDetail,
    ) : DernClientInterface by real {
        override suspend fun item(vault: String, name: String): ItemDetail = duringCall()
    }

    @Test
    fun rustGeneratesBothSshKeyKindsIncludingThePostQuantumHybrid() {
        val (repository, _) = repository(client)
        val classic = runBlocking { repository.generateSshKey(SshKeyAlgorithm.ED25519, "alice@phone", null, false) }
        val hybrid = runBlocking {
            repository.generateSshKey(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone", null, false)
        }

        assertEquals("sshKey", classic.kind)
        assertTrue(classic.publicValue.orEmpty().startsWith("ssh-ed25519 "))
        assertEquals("sshKey", hybrid.kind)
        assertTrue(hybrid.publicValue.orEmpty().startsWith("ssh-mldsa44-ed25519 "))
        assertTrue(hybrid.publicValue.orEmpty().endsWith(" alice@phone"))
        assertTrue(hybrid.value.startsWith("-----BEGIN OPENSSH PRIVATE KEY-----"))
        assertTrue(hybrid.fingerprint.orEmpty().startsWith("SHA256:"))
        assertTrue("two keys, two fingerprints", hybrid.fingerprint != classic.fingerprint)
    }

    @Test
    fun recordingAGeneratedKeyWhileLockedIsRefused() {
        val (repository, _) = repository(client)
        try {
            runBlocking { repository.generateSshKey(SshKeyAlgorithm.MLDSA44_ED25519, "", null, true) }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
        }
    }

    @Test
    fun rustMeasuresATypedSecretAndTheTypedCharactersAreWiped() {
        val (repository, _) = repository(client)
        val characters = "correct horse battery staple".toCharArray()
        val secret = SecretInput.adopt(characters)

        val strength = runBlocking { repository.measureSecretStrength(secret) }

        assertTrue(strength.effectiveBits > 0.0)
        assertTrue(secret.isWiped)
        assertTrue(characters.all { it == '\u0000' })
    }

    @Test
    fun aNewDeviceIsNotSetUp() {
        val (repository, _) = repository(client)
        assertEquals(DeviceStatus.NOT_SET_UP, runBlocking { repository.status() })
        assertEquals(null, runBlocking { repository.unlockMethod() })
    }

    @Test
    fun rustEncodesAPairingTicketAsASquareQrMatrix() {
        val (repository, _) = repository(client)
        val matrix = runBlocking { repository.qrMatrix("dernpair:example-ticket") }
        val width = matrix.width.toInt()
        assertTrue(width >= 21)
        assertEquals(width * width, matrix.modules.size)
        // The top-left finder pattern: a dark ring around a light one.
        assertTrue(matrix.modules[0] && matrix.modules[6] && matrix.modules[6 * width])
        assertTrue(!matrix.modules[width + 1])
    }

    @Test
    fun unlockingADeviceThatIsNotSetUpIsRefusedWithRustsText() {
        val (repository, _) = repository(client)
        try {
            runBlocking { repository.unlock(Protection.Passphrase("correct horse battery")) }
            fail("expected a failure")
        } catch (failure: DernFailure.Failed) {
            assertTrue(failure.userMessage, failure.userMessage.isNotBlank())
        }
    }

    @Test
    fun rustsLockedErrorMapsToLocked() {
        val (repository, _) = repository(client)
        try {
            runBlocking { repository.account() }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
            // Rust words it "Dern is locked"; the mapping depends on it.
        }
    }

    @Test
    fun everyLockReachesTheListenerAndMovesTheEpoch() {
        val (repository, lock) = repository(client)
        runBlocking { repository.lock() }
        runBlocking { client.osLocked() }
        assertEquals(2L, lock.epoch.value)
        assertEquals(listOf(LockReason.EXPLICIT, LockReason.OS_LOCKED), listenerReasons.toList())
    }

    @Test
    fun rustDropsAnItemWhenALockRunsDuringTheCall() {
        // The epoch is not wired to the listener here, so only Rust can
        // refuse the result.
        val slow = SlowClient(client) {
            client.lockWithReason(LockReason.IDLE)
            client.item("at:space/vault", "Example")
        }
        val (repository, lock) = repository(slow, wired = false)
        try {
            runBlocking { repository.item("at:space/vault", "Example") }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
            assertEquals(0L, lock.epoch.value)
            assertEquals(listOf(LockReason.IDLE), listenerReasons.toList())
        }
    }

    @Test
    fun theClientGuardDropsAnItemWhenRustsGuardIsBypassed() {
        // The slow client returns a decrypted item without asking Rust,
        // after a real lock ran: only the epoch guard stands in the way.
        val slow = SlowClient(client) {
            client.lockWithReason(LockReason.BACKGROUND)
            decryptedItem()
        }
        val (repository, lock) = repository(slow)
        try {
            runBlocking { repository.item("at:space/vault", "Example") }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
            assertEquals(1L, lock.epoch.value)
            assertEquals(listOf(LockReason.BACKGROUND), listenerReasons.toList())
        }
    }

    @Test
    fun withoutALockTheBypassedItemIsReturned() {
        val slow = SlowClient(client) { decryptedItem() }
        val (repository, _) = repository(slow)
        assertEquals("Example", runBlocking { repository.item("at:space/vault", "Example") }.name)
    }

    /** A device-key keyring whose key and presence key are always at hand: no prompt is ever refused. */
    private class AlwaysPresent : DeviceKeyVault, PresenceSigner {
        val signed = mutableListOf<ByteArray>()
        override val stored = true
        override val available = true
        override val strongBiometricAvailable = true
        override val biometricOnly = false
        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("no new key expected")
        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray = ByteArray(32) { 1 }
        override fun deleteStoredKey() {}
        override suspend fun publicKey(biometricOnly: Boolean) = PresencePublicKey(ByteArray(65) { 4 }, created = false)
        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray =
            message.copyOf().also { signed += it }
    }

    @Test
    fun rustRefusesEveryGatedOperationWithoutAnUnlockedKeyring() {
        val (repository, _) = repository(client)
        val present = AlwaysPresent()
        val protection = ProtectionProvider(present, present, repository)
        for (scope in ReauthenticationScope.entries) {
            val characters = "correct horse battery".toCharArray()
            var ran = false
            try {
                runBlocking {
                    protection.withReauthentication(scope, SecretInput.adopt(characters), acknowledgedRisk = true) {
                        ran = true
                    }
                }
                fail("expected Locked for $scope")
            } catch (_: DernFailure.Locked) {
                assertTrue("$scope never ran", !ran)
                assertTrue("the passphrase was wiped", characters.all { it == '\u0000' })
            }
        }
        assertTrue("nothing was signed: Rust issued no challenge", present.signed.isEmpty())
    }

    @Test
    fun rustRefusesATicketItNeverIssued() {
        val (repository, _) = repository(client)
        val forged = ReauthTicket(ByteArray(32) { 7 }, ReauthScope.EXPORT)
        try {
            runBlocking { repository.exportPlaintext("csv", forged) }
            fail("a forged ticket must be refused")
        } catch (_: DernFailure) {
        }
        try {
            runBlocking { repository.completeReauthentication(ByteArray(32) { 2 }, ReauthProof.PresenceSignature(ByteArray(64))) }
            fail("a proof for a challenge Rust never issued must be refused")
        } catch (_: DernFailure) {
        }
    }

    private fun decryptedItem() = ItemDetail(
        itemId = "item-1",
        name = "Example",
        kind = "#Login",
        vault = "at:space/vault",
        version = 1u,
        fields = listOf(ItemField(key = "password", value = "hunter2", derived = false)),
        notes = null,
        needsRotation = false,
        tags = emptyList(),
        favorite = false,
        archived = false,
        trashed = false,
        urls = emptyList<UrlBindingEntry>(),
        sections = emptyList<CustomSectionEntry>(),
        attachments = emptyList<AttachmentSummary>(),
        createdAt = 0u,
        updatedAt = 0u,
        deletedAt = null,
    )
}

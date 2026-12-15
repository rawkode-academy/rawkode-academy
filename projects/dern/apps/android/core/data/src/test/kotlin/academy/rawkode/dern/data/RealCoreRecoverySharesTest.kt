package academy.rawkode.dern.data

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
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

/**
 * Recovery shares (Shamir M-of-N) against the real core: the split, the
 * combine and the QR matrix all run in Rust, through the repository, on the
 * enrolled fixture device. Shares the Flutter app split in Dart combine
 * (the WP-C7 known-answer fixture), and both secret results are refused
 * while locked.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreRecoverySharesTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val lock = ListenerLockController()

    /** The app's lock state, wired to Rust's lock listener as DernApplication wires it. */
    private inner class ListenerLockController : LockController {
        val epoch = MutableStateFlow(0L)
        val hooks = LockHooks()
        override val lockEpoch: StateFlow<Long> = epoch
        override val screenCaptureAllowed = MutableStateFlow(false)
        override fun allowScreenCapture(allowed: Boolean) {}
        override fun lockNow(reason: LockReason) = runBlocking { client.lockWithReason(reason) }
        override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = hooks.register(stage, name, hook)
        override fun onUnlocked(origin: UnlockOrigin) {}
        override fun onAccountReset() {}

        fun onLocked() {
            epoch.value += 1
            hooks.runAll { it.run() }
        }
    }

    /** One split of the Flutter fixture. */
    private class FlutterSplit(val secret: String, val threshold: Int, val total: Int, val shares: List<String>)

    private fun flutterSplits(): List<FlutterSplit> {
        val file = File(System.getProperty("dern.flutterShamirFixture").orEmpty())
        assertTrue("missing the Flutter Shamir fixture: $file", file.isFile)
        val splits = JSONArray(file.readText())
        return (0 until splits.length()).map { index ->
            val split = splits.getJSONObject(index)
            val shares = split.getJSONArray("shares")
            FlutterSplit(
                secret = split.getString("secret"),
                threshold = split.getInt("threshold"),
                total = split.getInt("total"),
                shares = (0 until shares.length()).map(shares::getString),
            )
        }
    }

    @Before
    fun enrolAndUnlock() {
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
                override fun onLocked(reason: LockReason) = lock.onLocked()
            },
        )
        runBlocking { client.unlockFrom(Protection.DeviceKey(ByteArray(32) { 7 }), UnlockOrigin.APP) }
    }

    @After
    fun closeClient() {
        client.close()
    }

    private fun repository(): DernRepository {
        val fakes = Fakes()
        return DernRepository(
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
    }

    private fun pasted(text: String) = SecretInput.adopt(text.toCharArray())

    @Test
    fun sharesTheFlutterAppSplitInDartCombine() {
        val repository = repository()
        val splits = flutterSplits()
        assertTrue(splits.isNotEmpty())
        for (split in splits) {
            // Exactly the threshold, from the end, pasted with blank lines
            // and stray spaces, as a user pastes them.
            val some = split.shares.takeLast(split.threshold).joinToString("\n\n") { "  $it " }
            val recovered = runBlocking { repository.recoverSecretFromShares(pasted(some)) }
            assertEquals(split.secret, recovered.secret)
            assertEquals(split.threshold.toUInt(), recovered.threshold)
            assertEquals(split.threshold.toUInt(), recovered.sharesUsed)

            // Every share at once: the extras are checked against the rest.
            val all = runBlocking { repository.recoverSecretFromShares(pasted(split.shares.joinToString("\n"))) }
            assertEquals(split.secret, all.secret)
            assertEquals(split.total.toUInt(), all.sharesUsed)
        }
    }

    @Test
    fun tooFewSharesOrAForeignShareRecoverNothing() {
        val repository = repository()
        val (first, second) = flutterSplits().filter { it.threshold >= 2 }
        val tooFew = first.shares.take(first.threshold - 1).joinToString("\n")
        try {
            runBlocking { repository.recoverSecretFromShares(pasted(tooFew)) }
            fail("expected a failure below the threshold")
        } catch (_: DernFailure.Failed) {
        }
        val mixed = (first.shares.take(first.threshold - 1) + second.shares.first()).joinToString("\n")
        try {
            runBlocking { repository.recoverSecretFromShares(pasted(mixed)) }
            fail("expected a failure for shares of two splits")
        } catch (_: DernFailure.Failed) {
        }
    }

    @Test
    fun aSplitInRustRecoversFromAnyThresholdOfItsShares() {
        val repository = repository()
        val secret = "dern recovery ✓ 🔑"
        val split = runBlocking { repository.splitRecoveryShares(pasted(secret), threshold = 3, total = 5) }
        assertEquals(3u, split.threshold)
        assertEquals(5u, split.total)
        assertEquals((1..5).map(Int::toUInt), split.shares.map { it.index })
        assertTrue(split.shares.all { it.encoded.startsWith("dern-share:") })
        assertEquals(64, split.commitmentHex.length)
        for (chosen in listOf(listOf(0, 1, 2), listOf(4, 2, 0), listOf(1, 3, 4))) {
            val text = chosen.joinToString("\n") { split.shares[it].encoded }
            assertEquals(secret, runBlocking { repository.recoverSecretFromShares(pasted(text)) }.secret)
        }
    }

    @Test
    fun theSecretToSplitAndThePastedSharesAreWiped() {
        val repository = repository()
        val secret = pasted("wipe me")
        val split = runBlocking { repository.splitRecoveryShares(secret, threshold = 2, total = 2) }
        assertTrue(secret.isWiped)
        val shares = pasted(split.shares.joinToString("\n") { it.encoded })
        runBlocking { repository.recoverSecretFromShares(shares) }
        assertTrue(shares.isWiped)
    }

    @Test
    fun rustRefusesThresholdsOutsideTwoToSixteen() {
        val repository = repository()
        for ((threshold, total) in listOf(1 to 3, 4 to 3, 2 to 17, -1 to 3)) {
            try {
                runBlocking { repository.splitRecoveryShares(pasted("secret"), threshold, total) }
                fail("expected $threshold of $total to be refused")
            } catch (_: DernFailure.Failed) {
            }
        }
    }

    @Test
    fun aShareEncodesAsASquareQrMatrix() {
        val repository = repository()
        val share = flutterSplits().first().shares.first()
        val matrix = runBlocking { repository.qrMatrix(share) }
        val width = matrix.width.toInt()
        assertTrue(width >= 21 && (width - 17) % 4 == 0)
        assertEquals(width * width, matrix.modules.size)
    }

    @Test
    fun whileLockedNeitherTheSplitNorTheCombineReturnsASecret() {
        val repository = repository()
        val split = flutterSplits().first()
        lock.lockNow(LockReason.EXPLICIT)
        try {
            runBlocking { repository.recoverSecretFromShares(pasted(split.shares.joinToString("\n"))) }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
        }
        try {
            runBlocking { repository.splitRecoveryShares(pasted("secret"), threshold = 2, total = 3) }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
        }
    }
}

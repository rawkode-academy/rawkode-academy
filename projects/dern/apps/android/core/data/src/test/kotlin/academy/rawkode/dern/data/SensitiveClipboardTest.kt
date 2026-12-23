package academy.rawkode.dern.data

import academy.rawkode.dern.core.ClipboardStatus
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.SecretCopyKind
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/** [RustSensitiveClipboard]: the countdown is Rust's TTL, and a lock ends it. */
class SensitiveClipboardTest {
    private var now = 1_000_000L

    private fun clipboard(fakes: Fakes) =
        RustSensitiveClipboard(fakes.repository(Dispatchers.Unconfined), fakes.lock) { now }

    private fun status(seconds: Long?) = ClipboardStatus(seconds?.toULong())

    @Test
    fun theExpiryIsWhateverTtlRustReturns() {
        val fakes = Fakes(clientBehaviour = mapOf("copySecret" to { _ -> status(30) }))
        val clipboard = clipboard(fakes)

        runBlocking { clipboard.copySecret(SecretCopyKind.TOTP_CODE, "123456") }

        assertEquals(now + 30_000L, clipboard.expiry.value)
        assertEquals(listOf("copySecret"), fakes.recorder.clientNames())
    }

    @Test
    fun aFieldCopyGoesToRustWithoutTheValue() {
        val fakes = Fakes(clientBehaviour = mapOf("copyItemField" to { _ -> status(17) }))
        val clipboard = clipboard(fakes)

        runBlocking { clipboard.copyField("vault", "item", "password") }

        assertEquals(listOf("copyItemField"), fakes.recorder.clientNames())
        assertEquals(now + 17_000L, clipboard.expiry.value)
    }

    @Test
    fun aCustomFieldCopyGoesToRustByPositionWithoutTheValue() {
        val fakes = Fakes(clientBehaviour = mapOf("copyItemSectionFieldLabelled" to { _ -> status(30) }))
        val clipboard = clipboard(fakes)

        runBlocking { clipboard.copySectionField("vault", "item", section = 1, field = 2, "Extra", "PIN") }

        // By position and the label the user saw, so Rust refuses a field that moved.
        assertEquals(listOf("copyItemSectionFieldLabelled"), fakes.recorder.clientNames())
        assertEquals(now + 30_000L, clipboard.expiry.value)
    }

    @Test
    fun aClipboardWithoutCustomFieldCopiesRefusesInsteadOfCopyingInClear() {
        val plain = object : SensitiveClipboard {
            override val expiry = kotlinx.coroutines.flow.MutableStateFlow<Long?>(null)
            override suspend fun copyField(vault: String, item: String, field: String) = fail("copied")
            override suspend fun copySecret(kind: SecretCopyKind, value: String) = fail("copied")
            override suspend fun copyPublic(value: String) = fail("copied in clear")
            override suspend fun clearNow() {}
            override suspend fun refresh() {}
        }
        try {
            runBlocking { plain.copySectionField("vault", "item", 0, 0, "Extra", "PIN") }
            fail("expected a refusal")
        } catch (_: DernFailure.Failed) {
        }
    }

    @Test
    fun aPublicCopyKeepsTheLiveSecretClipsCountdown() {
        val fakes = Fakes(clientBehaviour = mapOf("copyPublic" to { _ -> status(12) }))
        val clipboard = clipboard(fakes)

        runBlocking { clipboard.copyPublic("https://example.com") }

        assertEquals(now + 12_000L, clipboard.expiry.value)
    }

    @Test
    fun wipeNowAndAnExpiredClipEndTheCountdown() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "copySecret" to { _ -> status(30) },
                "clearClipboard" to { _ -> status(null) },
                "expireClipboard" to { _ -> status(null) },
            ),
        )
        val clipboard = clipboard(fakes)

        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "hunter2") }
        runBlocking { clipboard.clearNow() }
        assertNull(clipboard.expiry.value)

        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "hunter2") }
        runBlocking { clipboard.refresh() }
        assertNull(clipboard.expiry.value)
    }

    @Test
    fun whatWasCopiedIsForgottenWithTheClip() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "copyItemField" to { _ -> status(30) },
                "clearClipboard" to { _ -> status(null) },
            ),
        )
        val clipboard = clipboard(fakes)
        val password = CopiedClip("Password", ItemReference("vault", "item"))
        clipboard.describe(password)
        assertNull("nothing was copied yet", clipboard.copied.value)

        runBlocking { clipboard.copyField("vault", "item", "password") }
        clipboard.describe(password)
        assertEquals(password, clipboard.copied.value)
        runBlocking { clipboard.copyField("vault", "item", "pin") }
        assertNull("another copy has a name of its own", clipboard.copied.value)

        clipboard.describe(password)
        runBlocking { clipboard.clearNow() }
        assertNull(clipboard.copied.value)

        runBlocking { clipboard.copyField("vault", "item", "password") }
        clipboard.describe(password)
        fakes.lock.lockNow(LockReason.EXPLICIT)
        assertNull(clipboard.copied.value)
    }

    @Test
    fun aLockEndsTheCountdown() {
        val fakes = Fakes(clientBehaviour = mapOf("copySecret" to { _ -> status(30) }))
        val clipboard = clipboard(fakes)
        runBlocking { clipboard.copySecret(SecretCopyKind.PAIRING_TICKET, "ticket") }

        fakes.lock.lockNow(LockReason.EXPLICIT)

        assertNull(clipboard.expiry.value)
    }

    @Test
    fun aCopyThatFinishesAfterALockIsWipedAgain() {
        lateinit var fakes: Fakes
        fakes = Fakes(
            clientBehaviour = mapOf(
                "copySecret" to { _ ->
                    // The lock lands while Rust writes the clip.
                    fakes.lock.lockNow(LockReason.EXPLICIT)
                    status(30)
                },
                "clearClipboard" to { _ -> status(null) },
            ),
        )
        val clipboard = clipboard(fakes)

        try {
            runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "hunter2") }
            fail("a copy across a lock must fail")
        } catch (e: DernFailure.Locked) {
            // Expected.
        }

        assertTrue("clearClipboard" in fakes.recorder.clientNames())
        assertNull(clipboard.expiry.value)
    }
}

package academy.rawkode.dern.data

import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * The protection helpers ported from the Flutter dispatcher: staging,
 * zeroing, the re-authentication method choice, a fresh prompt per gated
 * call and the wiping of typed passphrases.
 */
class ProtectionProviderTest {
    private class FakeStagedKey(override val key: ByteArray) : StagedDeviceKey {
        var committed = 0
        var rolledBack = 0

        override fun commit() {
            committed++
        }

        override fun rollback() {
            rolledBack++
        }
    }

    private class FakeVault(
        override val stored: Boolean = true,
        private val unwrapFailure: Exception? = null,
    ) : DeviceKeyVault {
        override val available = true
        override val strongBiometricAvailable = true
        val prompts = mutableListOf<UnlockPurpose>()
        val staged = mutableListOf<FakeStagedKey>()
        val unwrapped = mutableListOf<ByteArray>()
        var deleted = 0

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey =
            FakeStagedKey(ByteArray(32) { 5 }).also { staged += it }

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            unwrapFailure?.let { throw it }
            return ByteArray(32) { 9 }.also { unwrapped += it }
        }

        override fun deleteStoredKey() {
            deleted++
        }
    }

    private class FakeAuthority(
        private val method: UnlockMethod?,
        private val failure: Exception? = null,
    ) : ReauthenticationAuthority {
        val proofs = mutableListOf<Pair<ReauthScope, String>>()
        var wrongPassphrase = false

        override suspend fun unlockMethod(): UnlockMethod? {
            failure?.let { throw it }
            return method
        }

        override suspend fun provePassphrase(scope: ReauthScope, passphrase: String) {
            proofs += scope to passphrase
            if (wrongPassphrase) throw DernFailure.Failed("wrong passphrase")
        }
    }

    private fun secret(text: String): Pair<SecretInput, CharArray> {
        val characters = text.toCharArray()
        return SecretInput.adopt(characters) to characters
    }

    private fun CharArray.isZeroed() = all { it == '\u0000' }

    private fun <T> blocking(block: suspend () -> T): T = runBlocking { block() }

    // ── withNewProtection ───────────────────────────────────────────────────

    @Test
    fun aStagedKeyIsCommittedOnlyOnSuccessAndZeroedAfter() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        var seen: ByteArray? = null
        val result = blocking {
            provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) { protection ->
                val key = (protection as Protection.DeviceKey).key
                seen = key
                assertTrue("the key is live during the call", key.all { it == 5.toByte() })
                "sealed"
            }
        }
        assertEquals("sealed", result)
        val staged = vault.staged.single()
        assertEquals(1, staged.committed)
        assertEquals(0, staged.rolledBack)
        assertSame(staged.key, seen)
        assertTrue("key bytes are zero after a success", staged.key.all { it == 0.toByte() })
    }

    @Test
    fun aStagedKeyIsRolledBackOnThrowAndZeroedAfter() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        try {
            blocking {
                provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = true)) {
                    throw DernFailure.Failed("Rust refused")
                }
            }
            fail("the failure must propagate")
        } catch (e: DernFailure.Failed) {
            assertEquals("Rust refused", e.userMessage)
        }
        val staged = vault.staged.single()
        assertEquals(0, staged.committed)
        assertEquals(1, staged.rolledBack)
        assertTrue("key bytes are zero after a failure", staged.key.all { it == 0.toByte() })
    }

    @Test
    fun aCallerCancelledAfterRustResealedStillCommitsTheStagedKey() = runBlocking {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        val rustStarted = CompletableDeferred<Unit>()
        val rustMayFinish = CompletableDeferred<Unit>()
        var resealed = false
        val caller = launch {
            provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) {
                // As DernRepository.call runs the UniFFI call.
                withContext(Dispatchers.IO) {
                    rustStarted.complete(Unit)
                    rustMayFinish.await()
                    resealed = true
                }
            }
        }
        rustStarted.await()
        // A lock clears the session store, or the user leaves the screen.
        caller.cancel()
        rustMayFinish.complete(Unit)
        caller.join()

        assertTrue("the caller still sees its cancellation", caller.isCancelled)
        assertTrue("Rust finished the re-seal", resealed)
        val staged = vault.staged.single()
        assertEquals("the key the keyring is sealed with is kept", 1, staged.committed)
        assertEquals(0, staged.rolledBack)
        assertTrue(staged.key.all { it == 0.toByte() })
    }

    @Test
    fun aCallerCancelledWhileRustFailsStillRollsTheStagedKeyBack() = runBlocking {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        val rustStarted = CompletableDeferred<Unit>()
        val rustMayFinish = CompletableDeferred<Unit>()
        var failure: DernFailure? = null
        val caller = launch {
            try {
                provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) {
                    withContext(Dispatchers.IO) {
                        rustStarted.complete(Unit)
                        rustMayFinish.await()
                        throw DernFailure.Failed("Rust refused")
                    }
                }
            } catch (e: DernFailure) {
                failure = e
            }
        }
        rustStarted.await()
        caller.cancel()
        rustMayFinish.complete(Unit)
        caller.join()

        assertEquals("Rust refused", failure?.userMessage)

        val staged = vault.staged.single()
        assertEquals(0, staged.committed)
        assertEquals(1, staged.rolledBack)
        assertTrue(staged.key.all { it == 0.toByte() })
    }

    @Test
    fun aNewPassphraseIsWipedAfterSuccessAndFailure() {
        val provider = ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.PASSPHRASE))
        val (good, goodCharacters) = secret("correct horse battery")
        val passed = blocking {
            provider.withNewProtection(ProtectionChoice.Passphrase(good)) { (it as Protection.Passphrase).passphrase }
        }
        assertEquals("correct horse battery", passed)
        assertTrue(goodCharacters.isZeroed())
        assertTrue(good.isWiped)

        val (failing, failingCharacters) = secret("correct horse battery")
        try {
            blocking { provider.withNewProtection(ProtectionChoice.Passphrase(failing)) { throw DernFailure.Failed("no") } }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue(failingCharacters.isZeroed())
        assertTrue(failing.isWiped)
    }

    @Test
    fun aShortNewPassphraseIsRefusedBeforeRustAndWiped() {
        val provider = ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.PASSPHRASE))
        val (short, characters) = secret("seven77")
        var called = false
        try {
            blocking { provider.withNewProtection(ProtectionChoice.Passphrase(short)) { called = true } }
            fail("a short passphrase must be refused")
        } catch (_: DernFailure.Failed) {
        }
        assertFalse(called)
        assertTrue(characters.isZeroed())
    }

    // ── The re-authentication method choice ─────────────────────────────────

    @Test
    fun theMethodChoiceMatchesTheDispatcherForEveryUnlockMethod() {
        for (stored in listOf(true, false)) {
            for (passphraseGiven in listOf(true, false)) {
                assertEquals(
                    ReauthenticationMethod.DeviceKey,
                    chooseReauthenticationMethod(UnlockMethod.DEVICE_KEY, stored, passphraseGiven),
                )
                assertEquals(
                    ReauthenticationMethod.Passphrase,
                    chooseReauthenticationMethod(UnlockMethod.PASSPHRASE, stored, passphraseGiven),
                )
            }
        }
        // Unknown: the device key only when one is stored and no passphrase was given.
        assertEquals(ReauthenticationMethod.DeviceKey, chooseReauthenticationMethod(null, true, false))
        assertEquals(ReauthenticationMethod.Passphrase, chooseReauthenticationMethod(null, true, true))
        assertEquals(ReauthenticationMethod.Passphrase, chooseReauthenticationMethod(null, false, false))
        assertEquals(ReauthenticationMethod.Passphrase, chooseReauthenticationMethod(null, false, true))
    }

    @Test
    fun withReauthenticationUsesTheChosenMethodForEveryUnlockMethod() {
        // DEVICE_KEY: a prompt, even when a passphrase was typed (which is wiped).
        run {
            val vault = FakeVault()
            val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
            val (typed, characters) = secret("ignored passphrase")
            val protection = blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { it } }
            assertTrue(protection is Protection.DeviceKey)
            assertEquals(1, vault.prompts.size)
            assertTrue(characters.isZeroed())
        }
        // PASSPHRASE: no prompt, even with a stored key.
        run {
            val vault = FakeVault(stored = true)
            val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.PASSPHRASE))
            val (typed, _) = secret("my passphrase")
            val protection = blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { it } }
            assertEquals("my passphrase", (protection as Protection.Passphrase).passphrase)
            assertEquals(0, vault.prompts.size)
        }
        // Unknown (Rust failed to say): stored key and no passphrase → prompt.
        run {
            val vault = FakeVault(stored = true)
            val provider = ProtectionProvider(vault, FakeAuthority(null, failure = DernFailure.Failed("x")))
            val protection = blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { it } }
            assertTrue(protection is Protection.DeviceKey)
            assertEquals(1, vault.prompts.size)
        }
        // Unknown with a passphrase typed → the passphrase.
        run {
            val vault = FakeVault(stored = true)
            val provider = ProtectionProvider(vault, FakeAuthority(null))
            val (typed, _) = secret("typed passphrase")
            val protection = blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { it } }
            assertTrue(protection is Protection.Passphrase)
            assertEquals(0, vault.prompts.size)
        }
        // Unknown without a stored key → the passphrase field (none given: refused before Rust).
        run {
            val provider = ProtectionProvider(FakeVault(stored = false), FakeAuthority(null))
            assertEquals(ReauthenticationMethod.Passphrase, blocking { provider.reauthenticationMethod() })
            try {
                blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { it } }
                fail("an empty passphrase must be refused")
            } catch (e: DernFailure.Failed) {
                assertEquals("Enter your passphrase.", e.userMessage)
            }
        }
    }

    @Test
    fun theDialogAsksForAPassphraseOnlyForPassphraseKeyrings() {
        assertEquals(
            ReauthenticationMethod.DeviceKey,
            blocking { ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.DEVICE_KEY)).reauthenticationMethod() },
        )
        assertEquals(
            ReauthenticationMethod.Passphrase,
            blocking { ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.PASSPHRASE)).reauthenticationMethod() },
        )
    }

    // ── A fresh prompt per gated call ───────────────────────────────────────

    @Test
    fun twoGatedCallsInARowPromptTwiceAndZeroBothKeys() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        blocking {
            provider.withReauthentication(ReauthenticationScope.ExportPlaintext, null) { }
            provider.withReauthentication(ReauthenticationScope.ExportPlaintext, null) { }
        }
        assertEquals(2, vault.prompts.size)
        assertEquals(2, vault.unwrapped.size)
        assertTrue(vault.unwrapped.all { key -> key.all { it == 0.toByte() } })
    }

    @Test
    fun thePromptNamesWhatItAuthorises() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        blocking {
            provider.withReauthentication(ReauthenticationScope.ExportPlaintext, null) { }
            provider.withReauthentication(ReauthenticationScope.Purge, null) { }
            provider.withReauthentication(ReauthenticationScope.ChangeProtection, null) { }
            provider.withUnlockProtection(UnlockMethod.DEVICE_KEY, null) { }
        }
        assertEquals(
            listOf("Export passwords", "Delete all Dern data", "Change how Dern unlocks", "Unlock Dern"),
            vault.prompts.map { it.title },
        )
    }

    @Test
    fun anUnwrappedKeyIsZeroedWhenTheGatedCallThrows() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { throw DernFailure.Failed("no") } }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue(vault.unwrapped.single().all { it == 0.toByte() })
    }

    @Test
    fun aKeystoreFailureBecomesUserSafeText() {
        val provider = ProtectionProvider(
            FakeVault(unwrapFailure = IllegalStateException("Biometrics changed and invalidated this device key.")),
            FakeAuthority(UnlockMethod.DEVICE_KEY),
        )
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }
            fail("the failure must propagate")
        } catch (e: DernFailure.Failed) {
            assertEquals("Biometrics changed and invalidated this device key.", e.userMessage)
        }
        val internal = ProtectionProvider(
            FakeVault(unwrapFailure = java.security.ProviderException("keystore2 internal 0xdead")),
            FakeAuthority(UnlockMethod.DEVICE_KEY),
        )
        try {
            blocking { internal.withReauthentication(ReauthenticationScope.Purge, null) { } }
            fail("the failure must propagate")
        } catch (e: DernFailure.Failed) {
            assertFalse(e.userMessage.contains("0xdead"))
        }
    }

    // ── Passphrases ─────────────────────────────────────────────────────────

    @Test
    fun theReauthenticationPassphraseIsClearedAfterSuccessAndFailure() {
        val provider = ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.PASSPHRASE))
        val (good, goodCharacters) = secret("my passphrase")
        blocking { provider.withReauthentication(ReauthenticationScope.ExportBackup, good) { } }
        assertTrue(goodCharacters.isZeroed())
        assertTrue(good.isWiped)

        val (failing, failingCharacters) = secret("my passphrase")
        try {
            blocking {
                provider.withReauthentication(ReauthenticationScope.ExportBackup, failing) {
                    throw DernFailure.Failed("wrong passphrase")
                }
            }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue(failingCharacters.isZeroed())
        assertTrue(failing.isWiped)
    }

    @Test
    fun theUnlockPassphraseIsClearedAfterSuccessAndFailure() {
        val provider = ProtectionProvider(FakeVault(), FakeAuthority(UnlockMethod.PASSPHRASE))
        val (good, goodCharacters) = secret("my passphrase")
        val passed = blocking {
            provider.withUnlockProtection(UnlockMethod.PASSPHRASE, good) { (it as Protection.Passphrase).passphrase }
        }
        assertEquals("my passphrase", passed)
        assertTrue(goodCharacters.isZeroed())

        val (failing, failingCharacters) = secret("my passphrase")
        try {
            blocking { provider.withUnlockProtection(UnlockMethod.PASSPHRASE, failing) { throw DernFailure.Failed("no") } }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue(failingCharacters.isZeroed())
    }

    @Test
    fun aDeviceKeyUnlockPromptsAndZeroesTheKey() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakeAuthority(UnlockMethod.DEVICE_KEY))
        var during: ByteArray? = null
        blocking {
            provider.withUnlockProtection(UnlockMethod.DEVICE_KEY, null) {
                during = (it as Protection.DeviceKey).key.copyOf()
            }
        }
        assertArrayEquals(ByteArray(32) { 9 }, during)
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Unlock), vault.prompts)
        assertTrue(vault.unwrapped.single().all { it == 0.toByte() })
    }

    @Test
    fun aClientGatedScopeHasRustCheckThePassphraseFirst() {
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), authority)
        val (typed, _) = secret("my passphrase")
        blocking { provider.withReauthentication(ReauthenticationScope.DeletePasskey, typed) { } }
        assertEquals(listOf(ReauthScope.DELETE_PASSKEY to "my passphrase"), authority.proofs)

        authority.wrongPassphrase = true
        val (wrong, wrongCharacters) = secret("not it")
        var ran = false
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.AddDevice, wrong) { ran = true } }
            fail("a wrong passphrase must stop a client-gated operation")
        } catch (_: DernFailure.Failed) {
        }
        assertFalse(ran)
        assertTrue(wrongCharacters.isZeroed())
    }

    @Test
    fun aRustGatedScopeLeavesThePassphraseCheckToTheOperation() {
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), authority)
        for (scope in ReauthenticationScope.entries.filter { !it.clientGated }) {
            val (typed, _) = secret("my passphrase")
            blocking { provider.withReauthentication(scope, typed) { } }
        }
        assertTrue(authority.proofs.isEmpty())
        assertEquals(
            setOf(ReauthenticationScope.AddDevice, ReauthenticationScope.DeletePasskey),
            ReauthenticationScope.entries.filter { it.clientGated }.toSet(),
        )
    }

    @Test
    fun onlyPlaintextAndPasskeyExportsNeedTheRiskAcknowledgement() {
        assertEquals(
            setOf(ReauthenticationScope.ExportPlaintext, ReauthenticationScope.ExportPasskeys),
            ReauthenticationScope.entries.filter { it.needsRiskAcknowledgement }.toSet(),
        )
    }

    @Test
    fun aPassphraseChoiceNeverPrintsItsSecret() {
        val (typed, _) = secret("hunter2hunter2")
        val text = ProtectionChoice.Passphrase(typed).toString()
        assertFalse(text.contains("hunter2"))
        assertNull(Regex("hunter").find(text))
    }
}

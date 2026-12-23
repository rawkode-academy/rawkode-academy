package academy.rawkode.dern.data

import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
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
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.SecureRandom
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec

/**
 * The protection helpers: staging, zeroing, the re-authentication method
 * choice, the wiping of typed passphrases, and Rust re-authentication
 * tickets made from a fresh presence-key signature (WP-C4, A31, S10).
 *
 * [RustTickets] stands in for `dern-mobile`'s ticket book: it issues
 * challenges whose signed message has Rust's layout, verifies presence
 * signatures with the enrolled public key exactly as Rust does (P-256 ECDSA
 * over SHA-256), checks passphrases and spends every challenge once.
 * [FakePresenceSigner] holds a real P-256 key, standing in for the
 * auth-bound Keystore key, and signs only when its "prompt" is answered.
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
        override val biometricOnly: Boolean = false,
        private val unwrapFailure: Exception? = null,
    ) : DeviceKeyVault {
        override val available = true
        override val strongBiometricAvailable = true
        val prompts = mutableListOf<UnlockPurpose>()
        val staged = mutableListOf<FakeStagedKey>()
        val unwrapped = mutableListOf<ByteArray>()

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey =
            FakeStagedKey(ByteArray(32) { 5 }).also { staged += it }

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            unwrapFailure?.let { throw it }
            return ByteArray(32) { 9 }.also { unwrapped += it }
        }

        override fun deleteStoredKey() {}
    }

    /** What the user does at the system prompt. */
    private enum class Gesture { Confirm, Cancel }

    private class FakePresenceSigner(var gesture: Gesture = Gesture.Confirm) : PresenceSigner {
        var keyPair: KeyPair = newKeyPair()
        var created = false
        var invalidateNextSign = false
        var publicKeyFailure: Exception? = null
        val prompts = mutableListOf<UnlockPurpose>()
        val signedMessages = mutableListOf<ByteArray>()
        val bindings = mutableListOf<Boolean>()

        override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey {
            publicKeyFailure?.let { throw it }
            bindings += biometricOnly
            return PresencePublicKey(keyPair.public.encoded, created).also { created = false }
        }

        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
            bindings += biometricOnly
            prompts += purpose
            if (invalidateNextSign) {
                invalidateNextSign = false
                keyPair = newKeyPair()
                created = true
                throw PresenceKeyInvalidated("Biometrics changed and invalidated the key that confirms it is you.")
            }
            if (gesture == Gesture.Cancel) throw IllegalStateException("Authentication cancelled.")
            signedMessages += message.copyOf()
            return Signature.getInstance("SHA256withECDSA").run {
                initSign(keyPair.private)
                update(message)
                sign()
            }
        }

        companion object {
            fun newKeyPair(): KeyPair = KeyPairGenerator.getInstance("EC")
                .apply { initialize(ECGenParameterSpec("secp256r1")) }
                .generateKeyPair()
        }
    }

    /** `dern-mobile`'s challenges and tickets, as far as the provider can tell. */
    private class RustTickets(
        private val method: UnlockMethod?,
        private val unlockMethodFailure: Exception? = null,
        var enrolledKey: ByteArray? = null,
    ) : ReauthenticationAuthority {
        val passphrase = "my passphrase"
        val did = "did:plc:example"
        val challenges = mutableMapOf<String, ReauthChallenge>()
        val issued = mutableListOf<ReauthTicket>()
        val begun = mutableListOf<Pair<ReauthScope, Boolean>>()
        val proofs = mutableListOf<ReauthProof>()
        val enrolments = mutableListOf<Pair<Protection, ByteArray>>()
        val unlocks = mutableListOf<Pair<Protection, ByteArray?>>()
        var wrongPassphrases = 0
        var enrolmentFailure: Exception? = null

        /** What [presenceKeyEnrolled] answers instead of comparing, to stand in for a stale answer. */
        var enrolledAnswer: Boolean? = null

        override suspend fun unlockMethod(): UnlockMethod? {
            unlockMethodFailure?.let { throw it }
            return method
        }

        override suspend fun unlock(protection: Protection, presencePublicKey: ByteArray?): AccountInfo {
            unlocks += protection.copy() to presencePublicKey
            if (presencePublicKey != null) enrolledKey = presencePublicKey
            return valueOf(AccountInfo::class.java) as AccountInfo
        }

        override suspend fun beginReauthentication(scope: ReauthScope, acknowledgedRisk: Boolean): ReauthChallenge {
            begun += scope to acknowledgedRisk
            val nonce = ByteArray(32).also { SecureRandom().nextBytes(it) }
            val name = scopeName(scope).toByteArray()
            val message = "dern-reauth-v1".toByteArray() + nonce + byteArrayOf(name.size.toByte()) + name +
                did.toByteArray()
            return ReauthChallenge(nonce, scope, did, message, acknowledgedRisk, 60u)
                .also { challenges[nonce.toHex()] = it }
        }

        override suspend fun completeReauthentication(nonce: ByteArray, proof: ReauthProof): ReauthTicket {
            proofs += proof
            // A challenge is answered once, whatever the outcome.
            val challenge = challenges.remove(nonce.toHex()) ?: throw DernFailure.Failed("unknown challenge")
            val verified = when (proof) {
                is ReauthProof.Passphrase -> (proof.passphrase == passphrase).also { if (!it) wrongPassphrases++ }
                is ReauthProof.PresenceSignature -> verifies(challenge.signedMessage, proof.signature)
            }
            if (!verified) throw DernFailure.Failed("re-authentication failed")
            return ReauthTicket(ByteArray(32) { 7 }, challenge.scope).also { issued += it }
        }

        override suspend fun presenceKeyEnrolled(publicKey: ByteArray): Boolean =
            enrolledAnswer ?: (enrolledKey?.contentEquals(publicKey) == true)

        /** The device key the keyring is sealed with. */
        var sealedWith: ByteArray? = null

        override suspend fun keyringOpensWith(protection: Protection): Boolean =
            protection is Protection.DeviceKey && sealedWith?.contentEquals(protection.key) == true

        override suspend fun enrolPresenceKey(current: Protection, publicKey: ByteArray) {
            enrolmentFailure?.let { throw it }
            enrolments += current.copy() to publicKey
            enrolledKey = publicKey
        }

        private fun verifies(message: ByteArray, signature: ByteArray): Boolean {
            val enrolled = enrolledKey ?: return false
            val key = KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(enrolled))
            return try {
                Signature.getInstance("SHA256withECDSA").run {
                    initVerify(key)
                    update(message)
                    verify(signature)
                }
            } catch (_: java.security.SignatureException) {
                false
            }
        }

        private fun Protection.copy(): Protection = when (this) {
            is Protection.DeviceKey -> Protection.DeviceKey(key.copyOf())
            is Protection.Passphrase -> Protection.Passphrase(passphrase)
        }

        private fun scopeName(scope: ReauthScope) = when (scope) {
            ReauthScope.EXPORT -> "export"
            ReauthScope.CHANGE_PROTECTION -> "change-protection"
            ReauthScope.PURGE -> "purge"
            ReauthScope.ADD_DEVICE -> "add-device"
            ReauthScope.GRANT_OWNER -> "grant-owner"
            ReauthScope.CONFIRM_ACCOUNT -> "confirm-account"
            ReauthScope.LOOSEN_POLICY -> "loosen-policy"
            ReauthScope.DELETE_PASSKEY -> "delete-passkey"
            ReauthScope.REVOKE_DEVICE -> "revoke-device"
            ReauthScope.TRUST_APP -> "trust-app"
        }

        private fun ByteArray.toHex() = joinToString("") { "%02x".format(it) }
    }

    /** A device-key keyring whose presence key is enrolled. */
    private fun enrolledDeviceKey(
        vault: FakeVault = FakeVault(),
        signer: FakePresenceSigner = FakePresenceSigner(),
    ): Triple<ProtectionProvider, RustTickets, FakePresenceSigner> {
        val rust = RustTickets(UnlockMethod.DEVICE_KEY, enrolledKey = signer.keyPair.public.encoded)
        return Triple(ProtectionProvider(vault, signer, rust), rust, signer)
    }

    private fun secret(text: String): Pair<SecretInput, CharArray> {
        val characters = text.toCharArray()
        return SecretInput.adopt(characters) to characters
    }

    private fun CharArray.isZeroed() = all { it == '\u0000' }

    private fun ByteArray.isZeroed() = all { it == 0.toByte() }

    private fun <T> blocking(block: suspend () -> T): T = runBlocking { block() }

    // ── withNewProtection ───────────────────────────────────────────────────

    @Test
    fun aStagedKeyIsCommittedOnlyOnSuccessAndZeroedAfter() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakePresenceSigner(), RustTickets(UnlockMethod.DEVICE_KEY))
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
        assertTrue("key bytes are zero after a success", staged.key.isZeroed())
    }

    @Test
    fun aStagedKeyIsRolledBackOnThrowAndZeroedAfter() {
        val vault = FakeVault()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY)
        val provider = ProtectionProvider(vault, FakePresenceSigner(), rust)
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
        assertTrue("key bytes are zero after a failure", staged.key.isZeroed())
        assertTrue("no presence key is enrolled for a key that was not sealed", rust.enrolments.isEmpty())
    }

    @Test
    fun aStagedKeyTheKeyringIsSealedWithStaysWhenALaterStepFails() {
        val vault = FakeVault()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY)
        val provider = ProtectionProvider(vault, FakePresenceSigner(), rust)
        try {
            blocking {
                provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) { protection ->
                    rust.sealedWith = (protection as Protection.DeviceKey).key.copyOf()
                    throw DernFailure.Failed("The network failed after the keyring was saved")
                }
            }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        val staged = vault.staged.single()
        assertEquals("the key the keyring is sealed with is kept", 1, staged.committed)
        assertEquals(0, staged.rolledBack)
        assertTrue(staged.key.isZeroed())
    }

    @Test
    fun aNewDeviceKeyEnrolsItsPresenceKeyWithTheSameBinding() {
        val vault = FakeVault()
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY)
        val provider = ProtectionProvider(vault, signer, rust)
        blocking { provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = true)) { } }

        val (protection, publicKey) = rust.enrolments.single()
        assertArrayEquals("enrolled with the new key", ByteArray(32) { 5 }, (protection as Protection.DeviceKey).key)
        assertArrayEquals(signer.keyPair.public.encoded, publicKey)
        assertEquals("a biometric-only device key gets a biometric-only presence key", listOf(true), signer.bindings)
        assertEquals("no prompt beyond the one that sealed the key", 0, vault.prompts.size + signer.prompts.size)
    }

    @Test
    fun aFailedPresenceEnrolmentStillKeepsTheNewDeviceKey() {
        val vault = FakeVault()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY).apply { enrolmentFailure = DernFailure.Failed("no") }
        val provider = ProtectionProvider(vault, FakePresenceSigner(), rust)
        blocking { provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) { } }
        val staged = vault.staged.single()
        assertEquals("the keyring is sealed with it, so it stays", 1, staged.committed)
        assertEquals(0, staged.rolledBack)
        assertTrue(staged.key.isZeroed())
    }

    @Test
    fun aCallerCancelledAfterRustResealedStillCommitsTheStagedKey() = runBlocking {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakePresenceSigner(), RustTickets(UnlockMethod.DEVICE_KEY))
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
        assertTrue(staged.key.isZeroed())
    }

    @Test
    fun aCallerCancelledWhileRustFailsStillRollsTheStagedKeyBack() = runBlocking {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakePresenceSigner(), RustTickets(UnlockMethod.DEVICE_KEY))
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
        assertTrue(staged.key.isZeroed())
    }

    @Test
    fun aNewPassphraseIsWipedAfterSuccessAndFailure() {
        val rust = RustTickets(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), FakePresenceSigner(), rust)
        val (good, goodCharacters) = secret("correct horse battery")
        val passed = blocking {
            provider.withNewProtection(ProtectionChoice.Passphrase(good)) { (it as Protection.Passphrase).passphrase }
        }
        assertEquals("correct horse battery", passed)
        assertTrue(goodCharacters.isZeroed())
        assertTrue(good.isWiped)
        assertTrue("a passphrase keyring enrols no presence key", rust.enrolments.isEmpty())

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
        val provider = ProtectionProvider(FakeVault(), FakePresenceSigner(), RustTickets(UnlockMethod.PASSPHRASE))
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
        // DEVICE_KEY: a presence signature, even when a passphrase was typed (which is wiped).
        run {
            val (provider, rust, signer) = enrolledDeviceKey()
            val (typed, characters) = secret("ignored passphrase")
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { } }
            assertTrue(rust.proofs.single() is ReauthProof.PresenceSignature)
            assertEquals(1, signer.prompts.size)
            assertTrue(characters.isZeroed())
        }
        // PASSPHRASE: the passphrase goes to Rust, and nothing is signed, even with a stored key.
        run {
            val signer = FakePresenceSigner()
            val rust = RustTickets(UnlockMethod.PASSPHRASE, enrolledKey = signer.keyPair.public.encoded)
            val provider = ProtectionProvider(FakeVault(stored = true), signer, rust)
            val (typed, _) = secret("my passphrase")
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { } }
            assertEquals("my passphrase", (rust.proofs.single() as ReauthProof.Passphrase).passphrase)
            assertEquals(0, signer.prompts.size)
        }
        // Unknown (Rust failed to say): stored key and no passphrase → a signature.
        run {
            val signer = FakePresenceSigner()
            val rust = RustTickets(
                null,
                unlockMethodFailure = DernFailure.Failed("x"),
                enrolledKey = signer.keyPair.public.encoded,
            )
            val provider = ProtectionProvider(FakeVault(stored = true), signer, rust)
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }
            assertTrue(rust.proofs.single() is ReauthProof.PresenceSignature)
        }
        // Unknown with a passphrase typed → the passphrase.
        run {
            val signer = FakePresenceSigner()
            val rust = RustTickets(null)
            val provider = ProtectionProvider(FakeVault(stored = true), signer, rust)
            val (typed, _) = secret("my passphrase")
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, typed) { } }
            assertTrue(rust.proofs.single() is ReauthProof.Passphrase)
            assertEquals(0, signer.prompts.size)
        }
        // Unknown without a stored key → the passphrase field (none given: refused before Rust).
        run {
            val rust = RustTickets(null)
            val provider = ProtectionProvider(FakeVault(stored = false), FakePresenceSigner(), rust)
            assertEquals(ReauthenticationMethod.Passphrase, blocking { provider.reauthenticationMethod() })
            try {
                blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }
                fail("an empty passphrase must be refused")
            } catch (e: DernFailure.Failed) {
                assertEquals("Enter your passphrase.", e.userMessage)
            }
            assertTrue("nothing reached Rust", rust.begun.isEmpty() && rust.proofs.isEmpty())
        }
    }

    @Test
    fun theDialogAsksForAPassphraseOnlyForPassphraseKeyrings() {
        assertEquals(
            ReauthenticationMethod.DeviceKey,
            blocking {
                ProtectionProvider(FakeVault(), FakePresenceSigner(), RustTickets(UnlockMethod.DEVICE_KEY))
                    .reauthenticationMethod()
            },
        )
        assertEquals(
            ReauthenticationMethod.Passphrase,
            blocking {
                ProtectionProvider(FakeVault(), FakePresenceSigner(), RustTickets(UnlockMethod.PASSPHRASE))
                    .reauthenticationMethod()
            },
        )
    }

    // ── Tickets from presence signatures (S10) ──────────────────────────────

    @Test
    fun aGatedCallWithACachedKeyAndNoNewSignatureFails() {
        // The device key needs no prompt here: it is as good as cached. Only
        // a new signature can make a ticket, and the user gives none.
        val vault = FakeVault()
        val (provider, rust, signer) = enrolledDeviceKey(vault, FakePresenceSigner(Gesture.Cancel))
        for (scope in ReauthenticationScope.entries) {
            var ran = false
            try {
                blocking {
                    provider.withReauthentication(scope, null, acknowledgedRisk = true) { ran = true }
                }
                fail("$scope must not run without a new signature")
            } catch (_: DernFailure.Failed) {
            }
            assertFalse("$scope ran", ran)
        }
        assertTrue("Rust issued no ticket", rust.issued.isEmpty())
        assertTrue("no proof reached Rust", rust.proofs.isEmpty())
        assertEquals("the device key is never unwrapped as a proof", 0, vault.prompts.size)
        assertEquals(ReauthenticationScope.entries.size, signer.prompts.size)
    }

    @Test
    fun aReplayedSignatureCannotMakeATicket() {
        val (provider, rust, signer) = enrolledDeviceKey()
        blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }
        val old = signer.signedMessages.single()
        val replayed = Signature.getInstance("SHA256withECDSA").run {
            initSign(signer.keyPair.private)
            update(old)
            sign()
        }
        val challenge = blocking { rust.beginReauthentication(ReauthScope.PURGE, false) }
        try {
            blocking { rust.completeReauthentication(challenge.nonce, ReauthProof.PresenceSignature(replayed)) }
            fail("a signature over another challenge must be refused")
        } catch (_: DernFailure.Failed) {
        }
        assertEquals(1, rust.issued.size)
    }

    @Test
    fun aSignatureFromAKeyThatWasNotEnrolledCannotMakeATicket() {
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY, enrolledKey = FakePresenceSigner.newKeyPair().public.encoded)
            .apply { enrolledAnswer = true }
        val provider = ProtectionProvider(FakeVault(), signer, rust)
        var ran = false
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.AddDevice, null) { ran = true } }
            fail("an unenrolled key must not make a ticket")
        } catch (_: DernFailure.Failed) {
        }
        assertFalse(ran)
        assertTrue(rust.issued.isEmpty())
    }

    @Test
    fun theOperationGetsATicketForItsScopeSignedOverRustsExactMessage() {
        val (provider, rust, signer) = enrolledDeviceKey()
        for (scope in ReauthenticationScope.entries) {
            val ticket = blocking {
                provider.withReauthentication(scope, null, acknowledgedRisk = true) { it.copy(id = it.id.copyOf()) }
            }
            assertEquals(scope.rustScope, ticket.scope)
        }
        assertEquals(ReauthenticationScope.entries.size, rust.issued.size)
        // Every signature covers the challenge Rust built, and no other bytes.
        assertEquals(rust.begun.size, signer.signedMessages.size)
        for (message in signer.signedMessages) {
            assertTrue(message.copyOfRange(0, 14).contentEquals("dern-reauth-v1".toByteArray()))
            assertTrue(message.copyOfRange(message.size - rust.did.length, message.size).contentEquals(rust.did.toByteArray()))
        }
    }

    @Test
    fun aTicketIsZeroedWhenTheOperationReturnsOrThrows() {
        val (provider, rust, _) = enrolledDeviceKey()
        blocking { provider.withReauthentication(ReauthenticationScope.DeletePasskey, null) { } }
        try {
            blocking {
                provider.withReauthentication(ReauthenticationScope.AddDevice, null) { throw DernFailure.Failed("no") }
            }
            fail("the failure must propagate")
        } catch (_: DernFailure.Failed) {
        }
        assertEquals(2, rust.issued.size)
        assertTrue(rust.issued.all { it.id.isZeroed() })
    }

    @Test
    fun twoGatedCallsInARowSignTwiceAndNeverUnwrapTheDeviceKey() {
        val vault = FakeVault()
        val (provider, rust, signer) = enrolledDeviceKey(vault)
        blocking {
            provider.withReauthentication(ReauthenticationScope.ExportBackup, null) { }
            provider.withReauthentication(ReauthenticationScope.ExportBackup, null) { }
        }
        assertEquals(2, signer.prompts.size)
        assertEquals(2, rust.issued.size)
        assertEquals(0, vault.prompts.size)
    }

    @Test
    fun thePromptNamesWhatItAuthorises() {
        val vault = FakeVault()
        val (provider, _, signer) = enrolledDeviceKey(vault)
        blocking {
            provider.withReauthentication(ReauthenticationScope.ExportPlaintext, null, acknowledgedRisk = true) { }
            provider.withReauthentication(ReauthenticationScope.Purge, null) { }
            provider.withReauthentication(ReauthenticationScope.ChangeProtection, null) { }
            provider.withUnlockProtection(UnlockMethod.DEVICE_KEY, null) { }
        }
        assertEquals(
            listOf("Export passwords", "Delete all Dern data", "Change how Dern unlocks"),
            signer.prompts.map { it.title },
        )
        assertEquals(listOf("Unlock Dern"), vault.prompts.map { it.title })
    }

    @Test
    fun aKeyringWithoutAPresenceKeyEnrolsOneWithTheDeviceKeyFirst() {
        val vault = FakeVault(biometricOnly = true)
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY, enrolledKey = null)
        val provider = ProtectionProvider(vault, signer, rust)
        blocking { provider.withReauthentication(ReauthenticationScope.LoosenPolicy, null) { } }

        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), vault.prompts)
        val (protection, publicKey) = rust.enrolments.single()
        assertTrue(protection is Protection.DeviceKey)
        assertArrayEquals(signer.keyPair.public.encoded, publicKey)
        assertTrue("the unwrapped device key is zeroed", vault.unwrapped.single().isZeroed())
        assertTrue("the ticket still needed a new signature", rust.proofs.single() is ReauthProof.PresenceSignature)
        assertTrue("the presence key follows the device key's binding", signer.bindings.all { it })
    }

    @Test
    fun aNewlyMadePresenceKeyIsEnrolledEvenWhenTheKeyringHoldsAnother() {
        val signer = FakePresenceSigner().apply { created = true }
        val rust = RustTickets(UnlockMethod.DEVICE_KEY, enrolledKey = FakePresenceSigner.newKeyPair().public.encoded)
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, signer, rust)
        blocking { provider.withReauthentication(ReauthenticationScope.ChangeProtection, null) { } }
        assertArrayEquals(signer.keyPair.public.encoded, rust.enrolledKey)
        assertEquals(1, vault.prompts.size)
        assertEquals(1, rust.issued.size)
    }

    @Test
    fun aKeyringStillHoldingAnOlderPresenceKeyEnrolsTheKeystoreKeyBeforeSigning() {
        // The keyring holds the presence key of an earlier device key.
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY, enrolledKey = signer.keyPair.public.encoded)
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, signer, rust)
        // A protection change replaces the Keystore key, but enrolling it fails.
        signer.keyPair = FakePresenceSigner.newKeyPair()
        signer.created = true
        rust.enrolmentFailure = DernFailure.Failed("no")
        blocking { provider.withNewProtection(ProtectionChoice.DeviceKey(biometricOnly = false)) { } }
        assertFalse("the Keystore no longer reports the key as new", signer.created)
        assertFalse(rust.enrolledKey.contentEquals(signer.keyPair.public.encoded))

        // The next gated call notices the keyring holds another key and enrols this one first.
        rust.enrolmentFailure = null
        blocking { provider.withReauthentication(ReauthenticationScope.ExportBackup, null) { } }
        assertArrayEquals(signer.keyPair.public.encoded, rust.enrolledKey)
        assertEquals("one device-key prompt to enrol it", 1, vault.prompts.size)
        assertEquals("one signature, accepted", 1, rust.proofs.size)
        assertEquals(1, rust.issued.size)
    }

    @Test
    fun anInvalidatedPresenceKeyIsEnrolledAgainOnceThenSignsANewChallenge() {
        val vault = FakeVault()
        val signer = FakePresenceSigner().apply { invalidateNextSign = true }
        val (provider, rust, _) = enrolledDeviceKey(vault, signer)
        blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }

        assertArrayEquals("the replacement key is enrolled", signer.keyPair.public.encoded, rust.enrolledKey)
        assertEquals("one device-key prompt to enrol it", 1, vault.prompts.size)
        assertEquals("a challenge per signature", 2, rust.begun.size)
        assertEquals(1, rust.issued.size)
    }

    @Test
    fun aKeystoreFailureBecomesUserSafeText() {
        val signer = FakePresenceSigner().apply {
            publicKeyFailure = IllegalStateException("Biometrics changed and invalidated this device key.")
        }
        val (provider, _, _) = enrolledDeviceKey(signer = signer)
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.Purge, null) { } }
            fail("the failure must propagate")
        } catch (e: DernFailure.Failed) {
            assertEquals("Biometrics changed and invalidated this device key.", e.userMessage)
        }
        val internal = FakePresenceSigner().apply {
            publicKeyFailure = java.security.ProviderException("keystore2 internal 0xdead")
        }
        val (internalProvider, _, _) = enrolledDeviceKey(signer = internal)
        try {
            blocking { internalProvider.withReauthentication(ReauthenticationScope.Purge, null) { } }
            fail("the failure must propagate")
        } catch (e: DernFailure.Failed) {
            assertFalse(e.userMessage.contains("0xdead"))
        }
    }

    // ── The risk acknowledgement (S11) ──────────────────────────────────────

    @Test
    fun anExportThatNeedsTheRiskAcknowledgementIsRefusedWithoutItBeforeAnyPrompt() {
        val (provider, rust, signer) = enrolledDeviceKey()
        for (scope in ReauthenticationScope.entries.filter { it.needsRiskAcknowledgement }) {
            try {
                blocking { provider.withReauthentication(scope, null) { } }
                fail("$scope needs the acknowledgement")
            } catch (_: DernFailure.Failed) {
            }
        }
        assertTrue(rust.begun.isEmpty())
        assertTrue(signer.prompts.isEmpty())
    }

    @Test
    fun theAcknowledgementIsRecordedInTheChallengeOnlyForTheExportsThatTakeIt() {
        val (provider, rust, _) = enrolledDeviceKey()
        for (scope in ReauthenticationScope.entries) {
            blocking { provider.withReauthentication(scope, null, acknowledgedRisk = true) { } }
        }
        val acknowledged = rust.begun.filter { it.second }.map { it.first }
        assertEquals(listOf(ReauthScope.EXPORT, ReauthScope.EXPORT), acknowledged)
        assertEquals(
            setOf(ReauthenticationScope.ExportPlaintext, ReauthenticationScope.ExportPasskeys),
            ReauthenticationScope.entries.filter { it.needsRiskAcknowledgement }.toSet(),
        )
    }

    // ── Passphrases ─────────────────────────────────────────────────────────

    @Test
    fun aPassphraseProofGoesToRustThroughAChallengeAndIsWiped() {
        val rust = RustTickets(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), FakePresenceSigner(), rust)
        val (good, goodCharacters) = secret("my passphrase")
        val scope = blocking { provider.withReauthentication(ReauthenticationScope.ExportBackup, good) { it.scope } }
        assertEquals(ReauthScope.EXPORT, scope)
        assertEquals("my passphrase", (rust.proofs.single() as ReauthProof.Passphrase).passphrase)
        assertTrue(goodCharacters.isZeroed())
        assertTrue(good.isWiped)
    }

    @Test
    fun aWrongPassphraseIsCountedByRustAndStopsTheOperation() {
        val rust = RustTickets(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), FakePresenceSigner(), rust)
        val (wrong, wrongCharacters) = secret("not it")
        var ran = false
        try {
            blocking { provider.withReauthentication(ReauthenticationScope.AddDevice, wrong) { ran = true } }
            fail("a wrong passphrase must stop the operation")
        } catch (_: DernFailure.Failed) {
        }
        assertFalse(ran)
        assertEquals(1, rust.wrongPassphrases)
        assertTrue(rust.issued.isEmpty())
        assertTrue(wrongCharacters.isZeroed())
    }

    @Test
    fun theUnlockPassphraseIsClearedAfterSuccessAndFailure() {
        val provider = ProtectionProvider(FakeVault(), FakePresenceSigner(), RustTickets(UnlockMethod.PASSPHRASE))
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

    // ── Unlock ──────────────────────────────────────────────────────────────

    @Test
    fun aDeviceKeyUnlockPromptsAndZeroesTheKey() {
        val vault = FakeVault()
        val provider = ProtectionProvider(vault, FakePresenceSigner(), RustTickets(UnlockMethod.DEVICE_KEY))
        var during: ByteArray? = null
        blocking {
            provider.withUnlockProtection(UnlockMethod.DEVICE_KEY, null) {
                during = (it as Protection.DeviceKey).key.copyOf()
            }
        }
        assertArrayEquals(ByteArray(32) { 9 }, during)
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Unlock), vault.prompts)
        assertTrue(vault.unwrapped.single().isZeroed())
    }

    @Test
    fun aDeviceKeyUnlockEnrolsThePresenceKeyWithTheSamePrompt() {
        val vault = FakeVault(biometricOnly = true)
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.DEVICE_KEY)
        val provider = ProtectionProvider(vault, signer, rust)
        blocking { provider.unlock(UnlockMethod.DEVICE_KEY, null) }

        val (protection, presenceKey) = rust.unlocks.single()
        assertTrue(protection is Protection.DeviceKey)
        assertArrayEquals(signer.keyPair.public.encoded, presenceKey)
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Unlock), vault.prompts)
        assertTrue("signing needs no prompt at unlock", signer.prompts.isEmpty())
        assertEquals(listOf(true), signer.bindings)
        assertTrue(vault.unwrapped.single().isZeroed())
    }

    @Test
    fun aPassphraseUnlockEnrolsNoPresenceKey() {
        val signer = FakePresenceSigner()
        val rust = RustTickets(UnlockMethod.PASSPHRASE)
        val provider = ProtectionProvider(FakeVault(), signer, rust)
        val (typed, characters) = secret("my passphrase")
        blocking { provider.unlock(UnlockMethod.PASSPHRASE, typed) }
        assertNull(rust.unlocks.single().second)
        assertTrue(signer.bindings.isEmpty())
        assertTrue(characters.isZeroed())
    }

    @Test
    fun aPresenceKeyTheKeystoreCannotMakeNeverStopsAnUnlock() {
        val signer = FakePresenceSigner().apply { publicKeyFailure = java.security.ProviderException("no StrongBox") }
        val rust = RustTickets(UnlockMethod.DEVICE_KEY)
        val provider = ProtectionProvider(FakeVault(), signer, rust)
        blocking { provider.unlock(UnlockMethod.DEVICE_KEY, null) }
        assertNull(rust.unlocks.single().second)
    }

    @Test
    fun aPassphraseChoiceNeverPrintsItsSecret() {
        val (typed, _) = secret("hunter2hunter2")
        val text = ProtectionChoice.Passphrase(typed).toString()
        assertFalse(text.contains("hunter2"))
        assertNull(Regex("hunter").find(text))
    }
}

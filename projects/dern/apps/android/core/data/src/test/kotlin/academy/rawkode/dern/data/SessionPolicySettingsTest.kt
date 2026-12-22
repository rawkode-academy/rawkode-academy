package academy.rawkode.dern.data

import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.SessionPolicy
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * The idle-timeout and background settings: tightening applies at once,
 * loosening only after a fresh re-authentication whose Rust ticket goes
 * with it; the background grace is off by default, turned on only behind
 * that proof, and changed by the idle timeout only while it is on.
 */
class SessionPolicySettingsTest {
    private class FakeStore(var policy: SessionPolicy = SessionPolicy(300uL, 0uL)) : SessionPolicyStore {
        val writes = mutableListOf<Pair<SessionPolicy, ReauthTicket?>>()

        override suspend fun sessionPolicy(): SessionPolicy = policy

        override suspend fun setSessionPolicy(policy: SessionPolicy, reauthentication: ReauthTicket?): SessionPolicy {
            // The ticket is zeroed once the call returns: record a copy.
            writes += policy to reauthentication?.let { ReauthTicket(it.id.copyOf(), it.scope) }
            // As Rust does: a looser policy without a ticket for its scope is refused.
            val looser = policy.idleTtlSecs > this.policy.idleTtlSecs ||
                policy.backgroundGraceSecs > this.policy.backgroundGraceSecs
            if (looser && reauthentication?.scope != ReauthScope.LOOSEN_POLICY) {
                throw DernFailure.Failed("needs re-authentication")
            }
            // As Rust does: the grace is clamped to at most the idle timeout.
            val stored = policy.copy(backgroundGraceSecs = minOf(policy.backgroundGraceSecs, policy.idleTtlSecs))
            this.policy = stored
            return stored
        }
    }

    private class FakeVault : DeviceKeyVault {
        override val stored = true
        override val available = true
        override val strongBiometricAvailable = true
        override val biometricOnly = false

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray = error("an enrolled presence key needs no unwrap")

        override fun deleteStoredKey() {}
    }

    private class FakePresenceSigner(private val cancel: Boolean = false) : PresenceSigner {
        val prompts = mutableListOf<UnlockPurpose>()

        override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey =
            PresencePublicKey(ByteArray(65) { 4 }, created = false)

        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
            prompts += purpose
            if (cancel) throw IllegalStateException("Cancelled.")
            return ByteArray(64) { 1 }
        }
    }

    /** Rust's challenges and tickets: any signature or the right passphrase earns a ticket for the scope. */
    private class FakeAuthority(private val method: UnlockMethod) : ReauthenticationAuthority {
        val proofs = mutableListOf<ReauthProof>()

        override suspend fun unlockMethod(): UnlockMethod = method

        override suspend fun unlock(protection: Protection, presencePublicKey: ByteArray?): AccountInfo =
            error("not used")

        override suspend fun beginReauthentication(scope: ReauthScope, acknowledgedRisk: Boolean): ReauthChallenge =
            ReauthChallenge(ByteArray(32) { 2 }, scope, "did:plc:example", ByteArray(8), acknowledgedRisk, 60u)

        override suspend fun completeReauthentication(nonce: ByteArray, proof: ReauthProof): ReauthTicket {
            proofs += proof
            if (proof is ReauthProof.Passphrase && proof.passphrase != "correct horse") {
                throw DernFailure.Failed("re-authentication failed")
            }
            return ReauthTicket(ByteArray(32) { 7 }, ReauthScope.LOOSEN_POLICY)
        }

        override suspend fun presenceKeyEnrolled(publicKey: ByteArray): Boolean = true

        override suspend fun enrolPresenceKey(current: Protection, publicKey: ByteArray) = error("already enrolled")

        override suspend fun keyringOpensWith(protection: Protection): Boolean = false
    }

    private fun settings(
        store: FakeStore,
        method: UnlockMethod,
        signer: FakePresenceSigner = FakePresenceSigner(),
        authority: FakeAuthority = FakeAuthority(method),
    ) = SessionPolicySettings(store, ProtectionProvider(FakeVault(), signer, authority))

    @Test
    fun theDefaultIsFiveMinutesAndAChoiceOnTheScreen() {
        val store = FakeStore()
        assertEquals(300uL, runBlocking { settings(store, UnlockMethod.DEVICE_KEY).current() }.idleTtlSecs)
        assertTrue(300uL in SessionPolicySettings.IDLE_TIMEOUT_CHOICES)
    }

    @Test
    fun tighteningAppliesAtOnceWithoutAPrompt() {
        val store = FakeStore()
        val signer = FakePresenceSigner()
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)
        val passphrase = SecretInput.adopt("not needed".toCharArray())

        val stored = runBlocking {
            settings(store, UnlockMethod.PASSPHRASE, signer, authority).setIdleTimeout(60uL, passphrase)
        }

        assertEquals(SessionPolicy(60uL, 0uL), stored)
        assertEquals(listOf(SessionPolicy(60uL, 0uL) to null), store.writes)
        assertTrue(signer.prompts.isEmpty())
        assertTrue(authority.proofs.isEmpty())
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun raisingWithTheDeviceKeyPromptsForLoosenPolicyAndHandsRustTheTicket() {
        val store = FakeStore()
        val signer = FakePresenceSigner()
        val authority = FakeAuthority(UnlockMethod.DEVICE_KEY)
        val settings = settings(store, UnlockMethod.DEVICE_KEY, signer, authority)
        assertTrue(runBlocking { settings.loosens(1800uL) })

        runBlocking { settings.setIdleTimeout(1800uL, null) }

        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), signer.prompts)
        assertTrue(authority.proofs.single() is ReauthProof.PresenceSignature)
        val (policy, ticket) = store.writes.single()
        // The background grace stays as it was: no longer in the background.
        assertEquals(SessionPolicy(1800uL, 0uL), policy)
        assertEquals(ReauthScope.LOOSEN_POLICY, ticket?.scope)
    }

    @Test
    fun raisingWithAPassphraseHasRustCheckItAndWipesIt() {
        val store = FakeStore()
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)
        val passphrase = SecretInput.adopt("correct horse".toCharArray())

        runBlocking {
            settings(store, UnlockMethod.PASSPHRASE, authority = authority).setIdleTimeout(900uL, passphrase)
        }

        assertEquals(ReauthProof.Passphrase("correct horse"), authority.proofs.single())
        assertEquals(ReauthScope.LOOSEN_POLICY, store.writes.single().second?.scope)
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun raisingWithoutReauthenticationIsImpossible() {
        val store = FakeStore()
        val cancelling = FakePresenceSigner(cancel = true)

        try {
            runBlocking { settings(store, UnlockMethod.DEVICE_KEY, cancelling).setIdleTimeout(1800uL, null) }
            fail("expected the cancelled prompt to fail")
        } catch (_: DernFailure) {
            // The prompt was cancelled.
        }
        try {
            runBlocking { settings(store, UnlockMethod.PASSPHRASE).setIdleTimeout(1800uL, null) }
            fail("expected an empty passphrase to be refused")
        } catch (_: DernFailure) {
            // Never sent to Rust.
        }
        try {
            val wrong = SecretInput.adopt("wrong".toCharArray())
            runBlocking { settings(store, UnlockMethod.PASSPHRASE).setIdleTimeout(1800uL, wrong) }
            fail("expected a wrong passphrase to be refused")
        } catch (_: DernFailure) {
            // Rust refused the proof; no ticket.
        }

        assertTrue(store.writes.isEmpty())
        assertEquals(300uL, store.policy.idleTtlSecs)
        assertFalse(runBlocking { settings(store, UnlockMethod.DEVICE_KEY).loosens(300uL) })
        assertNull(store.writes.firstOrNull())
    }

    @Test
    fun keepingUnlockedInBackgroundIsOffByDefault() {
        val store = FakeStore()
        val settings = settings(store, UnlockMethod.DEVICE_KEY)

        assertFalse(SessionPolicySettings.keepsUnlockedInBackground(runBlocking { settings.current() }))
        assertTrue(runBlocking { settings.backgroundLoosens(true) })
        assertFalse(runBlocking { settings.backgroundLoosens(false) })
    }

    @Test
    fun turningKeepUnlockedOnPromptsForLoosenPolicyAndGraceIsTheIdleTimeout() {
        val store = FakeStore()
        val signer = FakePresenceSigner()
        val authority = FakeAuthority(UnlockMethod.DEVICE_KEY)

        val stored = runBlocking {
            settings(store, UnlockMethod.DEVICE_KEY, signer, authority).setKeepUnlockedInBackground(true, null)
        }

        assertEquals(SessionPolicy(300uL, 300uL), stored)
        assertTrue(SessionPolicySettings.keepsUnlockedInBackground(stored))
        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), signer.prompts)
        assertEquals(ReauthScope.LOOSEN_POLICY, store.writes.single().second?.scope)
    }

    @Test
    fun turningKeepUnlockedOnWithoutReauthenticationIsImpossible() {
        val store = FakeStore()

        try {
            runBlocking {
                settings(store, UnlockMethod.DEVICE_KEY, FakePresenceSigner(cancel = true)).setKeepUnlockedInBackground(true, null)
            }
            fail("expected the cancelled prompt to fail")
        } catch (_: DernFailure) {
            // The prompt was cancelled.
        }
        try {
            val wrong = SecretInput.adopt("wrong".toCharArray())
            runBlocking { settings(store, UnlockMethod.PASSPHRASE).setKeepUnlockedInBackground(true, wrong) }
            fail("expected a wrong passphrase to be refused")
        } catch (_: DernFailure) {
            // Rust refused the proof; no ticket.
        }

        assertTrue(store.writes.isEmpty())
        assertEquals(0uL, store.policy.backgroundGraceSecs)
    }

    @Test
    fun turningKeepUnlockedOffAppliesAtOnceWithoutAPrompt() {
        val store = FakeStore(SessionPolicy(900uL, 900uL))
        val signer = FakePresenceSigner()
        val passphrase = SecretInput.adopt("not needed".toCharArray())

        val stored = runBlocking {
            settings(store, UnlockMethod.PASSPHRASE, signer).setKeepUnlockedInBackground(false, passphrase)
        }

        assertEquals(SessionPolicy(900uL, 0uL), stored)
        assertEquals(listOf(SessionPolicy(900uL, 0uL) to null), store.writes)
        assertTrue(signer.prompts.isEmpty())
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun whileKeepingUnlockedTheGraceFollowsTheIdleTimeout() {
        val store = FakeStore(SessionPolicy(300uL, 300uL))
        val signer = FakePresenceSigner()
        val settings = settings(store, UnlockMethod.DEVICE_KEY, signer)

        // Shorter: tighter in both, so no prompt.
        assertEquals(SessionPolicy(60uL, 60uL), runBlocking { settings.setIdleTimeout(60uL, null) })
        assertTrue(signer.prompts.isEmpty())
        // Longer: one proof covers both.
        assertEquals(SessionPolicy(900uL, 900uL), runBlocking { settings.setIdleTimeout(900uL, null) })
        assertEquals(1, signer.prompts.size)
        assertEquals(ReauthScope.LOOSEN_POLICY, store.writes.last().second?.scope)
    }
}

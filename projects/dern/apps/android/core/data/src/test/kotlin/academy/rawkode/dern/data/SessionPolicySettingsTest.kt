package academy.rawkode.dern.data

import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthScope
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
 * The idle-timeout setting: tightening applies at once, loosening only
 * after a fresh re-authentication whose proof goes to Rust, and the
 * background grace is never changed by it.
 */
class SessionPolicySettingsTest {
    private class FakeStore(var policy: SessionPolicy = SessionPolicy(300uL, 0uL)) : SessionPolicyStore {
        val writes = mutableListOf<Pair<SessionPolicy, Protection?>>()

        override suspend fun sessionPolicy(): SessionPolicy = policy

        override suspend fun setSessionPolicy(policy: SessionPolicy, reauthentication: Protection?): SessionPolicy {
            writes += policy to reauthentication
            // As Rust does: a looser policy without a proof is refused.
            if (policy.idleTtlSecs > this.policy.idleTtlSecs && reauthentication == null) {
                throw DernFailure.Failed("needs re-authentication")
            }
            this.policy = policy
            return policy
        }
    }

    private class FakeVault(private val cancel: Boolean = false) : DeviceKeyVault {
        override val stored = true
        override val available = true
        override val strongBiometricAvailable = true
        val prompts = mutableListOf<UnlockPurpose>()

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            if (cancel) throw IllegalStateException("Cancelled.")
            return ByteArray(32) { 3 }
        }

        override fun deleteStoredKey() {}
    }

    private class FakeAuthority(private val method: UnlockMethod) : ReauthenticationAuthority {
        override suspend fun unlockMethod(): UnlockMethod = method

        override suspend fun provePassphrase(scope: ReauthScope, passphrase: String) = error("not client-gated")
    }

    private fun settings(store: FakeStore, vault: FakeVault, method: UnlockMethod) =
        SessionPolicySettings(store, ProtectionProvider(vault, FakeAuthority(method)))

    @Test
    fun theDefaultIsFiveMinutesAndAChoiceOnTheScreen() {
        val store = FakeStore()
        assertEquals(300uL, runBlocking { settings(store, FakeVault(), UnlockMethod.DEVICE_KEY).current() }.idleTtlSecs)
        assertTrue(300uL in SessionPolicySettings.IDLE_TIMEOUT_CHOICES)
    }

    @Test
    fun tighteningAppliesAtOnceWithoutAPrompt() {
        val store = FakeStore()
        val vault = FakeVault()
        val passphrase = SecretInput.adopt("not needed".toCharArray())

        val stored = runBlocking { settings(store, vault, UnlockMethod.PASSPHRASE).setIdleTimeout(60uL, passphrase) }

        assertEquals(SessionPolicy(60uL, 0uL), stored)
        assertEquals(listOf(SessionPolicy(60uL, 0uL) to null), store.writes)
        assertTrue(vault.prompts.isEmpty())
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun raisingWithTheDeviceKeyPromptsForLoosenPolicyAndHandsRustTheProof() {
        val store = FakeStore()
        val vault = FakeVault()
        val settings = settings(store, vault, UnlockMethod.DEVICE_KEY)
        assertTrue(runBlocking { settings.loosens(1800uL) })

        runBlocking { settings.setIdleTimeout(1800uL, null) }

        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)), vault.prompts)
        val (policy, proof) = store.writes.single()
        // The background grace stays as it was: no longer in the background.
        assertEquals(SessionPolicy(1800uL, 0uL), policy)
        assertTrue(proof is Protection.DeviceKey)
    }

    @Test
    fun raisingWithAPassphraseHandsRustThePassphraseAndWipesIt() {
        val store = FakeStore()
        val passphrase = SecretInput.adopt("correct horse".toCharArray())

        runBlocking { settings(store, FakeVault(), UnlockMethod.PASSPHRASE).setIdleTimeout(900uL, passphrase) }

        assertEquals(Protection.Passphrase("correct horse"), store.writes.single().second)
        assertTrue(passphrase.isWiped)
    }

    @Test
    fun raisingWithoutReauthenticationIsImpossible() {
        val store = FakeStore()
        val vault = FakeVault(cancel = true)

        try {
            runBlocking { settings(store, vault, UnlockMethod.DEVICE_KEY).setIdleTimeout(1800uL, null) }
            fail("expected the cancelled prompt to fail")
        } catch (_: DernFailure) {
            // The prompt was cancelled.
        }
        try {
            runBlocking { settings(store, FakeVault(), UnlockMethod.PASSPHRASE).setIdleTimeout(1800uL, null) }
            fail("expected an empty passphrase to be refused")
        } catch (_: DernFailure) {
            // Never sent to Rust.
        }

        assertTrue(store.writes.isEmpty())
        assertEquals(300uL, store.policy.idleTtlSecs)
        assertFalse(runBlocking { settings(store, vault, UnlockMethod.DEVICE_KEY).loosens(300uL) })
        assertNull(store.writes.firstOrNull())
    }
}

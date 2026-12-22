package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.PresencePublicKey
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationAuthority
import academy.rawkode.dern.data.StagedDeviceKey
import academy.rawkode.dern.data.UnlockPurpose
import academy.rawkode.dern.root.FakeLockController
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * The lock screen's unlock source: the keyring's own method, a fresh
 * device-key prompt that zeroes the key, and a passphrase Rust checks and
 * the app wipes, and a lock that wins over an unlock in flight.
 */
class ProtectionUnlockSourceTest {
    private class FakeVault(override val stored: Boolean, private val onPrompt: () -> Unit = {}) : DeviceKeyVault {
        override val available = true
        override val strongBiometricAvailable = true
        override val biometricOnly = false
        val prompts = mutableListOf<UnlockPurpose>()
        val keys = mutableListOf<ByteArray>()

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("not used")

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            onPrompt()
            return ByteArray(32) { 9 }.also { keys += it }
        }

        override fun deleteStoredKey() {}
    }

    private class FakePresence : PresenceSigner {
        override suspend fun publicKey(biometricOnly: Boolean) = PresencePublicKey(ByteArray(65) { 4 }, created = false)

        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray =
            error("an unlock signs nothing")
    }

    /** Rust: opens with "correct horse" or any device key, and knows how the keyring is sealed. */
    private class FakeAuthority(
        private val method: UnlockMethod?,
        private val methodFails: Boolean = false,
        private val onUnlock: () -> Unit = {},
    ) : ReauthenticationAuthority {
        val unlocks = mutableListOf<Protection>()

        override suspend fun unlockMethod(): UnlockMethod? {
            if (methodFails) throw DernFailure.Failed("no keyring")
            return method
        }

        override suspend fun unlock(protection: Protection, presencePublicKey: ByteArray?): AccountInfo {
            unlocks += protection
            onUnlock()
            if (protection is Protection.Passphrase && protection.passphrase != "correct horse") {
                throw DernFailure.Failed("wrong passphrase or corrupted keyring")
            }
            return AccountInfo("did:plc:example", "device", "Pixel")
        }

        override suspend fun beginReauthentication(scope: ReauthScope, acknowledgedRisk: Boolean): ReauthChallenge =
            error("not used")

        override suspend fun completeReauthentication(nonce: ByteArray, proof: ReauthProof): ReauthTicket =
            error("not used")

        override suspend fun presenceKeyEnrolled(publicKey: ByteArray): Boolean = true

        override suspend fun enrolPresenceKey(current: Protection, publicKey: ByteArray) {}

        override suspend fun keyringOpensWith(protection: Protection): Boolean = false
    }

    private fun source(authority: FakeAuthority, vault: FakeVault, lock: FakeLockController = FakeLockController()) =
        ProtectionUnlockSource(authority, vault, ProtectionProvider(vault, FakePresence(), authority), lock)

    @Test
    fun theMethodIsTheKeyringsOwnAndOtherwiseTheDeviceKeyOnlyWhenOneIsStored() {
        fun method(stored: UnlockMethod?, keyStored: Boolean, fails: Boolean = false) =
            runBlocking { source(FakeAuthority(stored, fails), FakeVault(keyStored)).unlockMethod() }

        assertEquals(UnlockMethod.PASSPHRASE, method(UnlockMethod.PASSPHRASE, keyStored = true))
        assertEquals(UnlockMethod.DEVICE_KEY, method(UnlockMethod.DEVICE_KEY, keyStored = false))
        assertEquals(UnlockMethod.DEVICE_KEY, method(null, keyStored = true))
        assertEquals(UnlockMethod.PASSPHRASE, method(null, keyStored = false))
        assertEquals(UnlockMethod.PASSPHRASE, method(null, keyStored = false, fails = true))
    }

    @Test
    fun aWrongPassphraseFailsWithRustsMessageAndIsWiped() {
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)
        val input = SecretInput.adopt("wrong".toCharArray())

        try {
            runBlocking { source(authority, FakeVault(stored = false)).unlock(UnlockMethod.PASSPHRASE, input) }
            fail("a wrong passphrase must not unlock")
        } catch (e: DernFailure.Failed) {
            assertEquals("wrong passphrase or corrupted keyring", e.userMessage)
        }
        assertEquals(listOf<Protection>(Protection.Passphrase("wrong")), authority.unlocks)
        assertTrue(input.isWiped)
    }

    @Test
    fun anEmptyPassphraseNeverReachesRust() {
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE)

        try {
            runBlocking { source(authority, FakeVault(stored = false)).unlock(UnlockMethod.PASSPHRASE, SecretInput.empty()) }
            fail("an empty passphrase must not unlock")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue("an empty passphrase would only spend an attempt", authority.unlocks.isEmpty())
    }

    @Test
    fun theDeviceKeyIsUnwrappedBehindAnUnlockPromptAndZeroed() {
        val authority = FakeAuthority(UnlockMethod.DEVICE_KEY)
        val vault = FakeVault(stored = true)
        val stray = SecretInput.adopt("typed before".toCharArray())

        runBlocking { source(authority, vault).unlock(UnlockMethod.DEVICE_KEY, stray) }

        assertEquals(listOf<UnlockPurpose>(UnlockPurpose.Unlock), vault.prompts)
        assertTrue(authority.unlocks.single() is Protection.DeviceKey)
        assertTrue("the key is zeroed after the call", vault.keys.single().all { it == 0.toByte() })
        assertTrue("a passphrase given alongside the device key is wiped", stray.isWiped)
    }

    @Test
    fun aLockWhileThePromptIsUpKeepsTheDeviceKeyFromRust() {
        val lock = FakeLockController()
        val authority = FakeAuthority(UnlockMethod.DEVICE_KEY)
        val vault = FakeVault(stored = true, onPrompt = { lock.bump() })

        try {
            runBlocking { source(authority, vault, lock).unlock(UnlockMethod.DEVICE_KEY, null) }
            fail("an unlock after a lock must not reach Rust")
        } catch (_: DernFailure.Locked) {
        }
        assertTrue("Rust never saw the key", authority.unlocks.isEmpty())
        assertTrue("the key is zeroed", vault.keys.single().all { it == 0.toByte() })
    }

    @Test
    fun aLockWhileRustUnlocksLocksRustAgain() {
        val lock = FakeLockController()
        val authority = FakeAuthority(UnlockMethod.PASSPHRASE, onUnlock = { lock.bump() })

        try {
            runBlocking {
                source(authority, FakeVault(stored = false), lock)
                    .unlock(UnlockMethod.PASSPHRASE, SecretInput.adopt("correct horse".toCharArray()))
            }
            fail("an unlock overtaken by a lock must fail")
        } catch (_: DernFailure.Locked) {
        }
        assertEquals(1, authority.unlocks.size)
        assertEquals(listOf(LockReason.EXPLICIT), lock.lockReasons)
    }
}

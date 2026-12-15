package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * Changing how the keyring unlocks, through the real repository over a
 * recording client: the current protection is proven to Rust first, the
 * change never runs without that proof, and a keyring that moves to a
 * passphrase loses its Keystore key.
 */
class KeyringProtectionTest {
    private class FakeStagedKey : StagedDeviceKey {
        override val key = ByteArray(32) { 5 }
        var committed = 0
        var rolledBack = 0

        override fun commit() {
            committed++
        }

        override fun rollback() {
            rolledBack++
        }
    }

    /** The Keystore device key: [stored] when the keyring is sealed with it. */
    private class FakeVault(override val stored: Boolean) : DeviceKeyVault {
        override val available = true
        override val strongBiometricAvailable = true
        override val biometricOnly = false
        val prompts = mutableListOf<UnlockPurpose>()
        val staged = mutableListOf<FakeStagedKey>()
        var deleted = 0

        override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = FakeStagedKey().also { staged += it }

        override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
            prompts += purpose
            return ByteArray(32) { 9 }
        }

        override fun deleteStoredKey() {
            deleted++
        }
    }

    /** A presence key whose prompt the user answers. */
    private class FakePresence : PresenceSigner {
        val prompts = mutableListOf<UnlockPurpose>()

        override suspend fun publicKey(biometricOnly: Boolean) = PresencePublicKey(ByteArray(65) { 4 }, created = false)

        override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
            prompts += purpose
            return ByteArray(64) { 3 }
        }
    }

    private val currentPassphrase = "current passphrase"

    /**
     * The repository over a client whose keyring is sealed with [method]:
     * Rust issues a ticket only for the current passphrase or a presence
     * signature, as `complete_reauth` does.
     */
    private fun fakes(method: UnlockMethod, presenceEnrolled: Boolean = true) = Fakes(
        clientBehaviour = mapOf(
            "unlockMethod" to { _ -> method },
            "presenceKeyEnrolledIs" to { _ -> presenceEnrolled },
            "completeReauth" to { arguments ->
                when (val proof = arguments[1] as ReauthProof) {
                    is ReauthProof.Passphrase ->
                        if (proof.passphrase != currentPassphrase) throw DernException.Failed("wrong passphrase")
                    is ReauthProof.PresenceSignature -> Unit
                }
                academy.rawkode.dern.core.ReauthTicket(ByteArray(16) { 1 }, ReauthScope.CHANGE_PROTECTION)
            },
        ),
    )

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    /** The protection change over the repository, whose stored device key is [vault], as in the app. */
    private fun keyringProtection(fakes: Fakes, vault: FakeVault, presence: PresenceSigner = FakePresence()): KeyringProtection {
        val repository = DernRepository(
            handle = { fakes.client },
            lock = fakes.lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = vault,
            signIn = fakes.signIn,
            recovery = fakes.recovery,
            approvals = fakes.approvals,
            functions = fakes.functions,
            io = Dispatchers.Unconfined,
        )
        return KeyringProtection(ProtectionProvider(vault, presence, repository), repository)
    }

    @Test
    fun changingToAPassphraseProvesTheCurrentOneAndDeletesTheStoredKey() {
        val fakes = fakes(UnlockMethod.PASSPHRASE)
        val current = secret(currentPassphrase)
        val replacement = secret("a new passphrase")

        val vault = FakeVault(stored = false)
        runBlocking {
            keyringProtection(fakes, vault).change(current, ProtectionChoice.Passphrase(replacement))
        }

        val calls = fakes.recorder.clientNames()
        // The proof comes first, for the change-protection scope, and the
        // re-seal runs only after Rust issued the ticket.
        val begin = calls.indexOf("beginReauth")
        val complete = calls.indexOf("completeReauth")
        val change = calls.indexOf("changeProtectionWithReauth")
        assertTrue(calls.toString(), begin in 0 until complete && complete < change)
        assertEquals("the keyring's Keystore key is deleted", 1, vault.deleted)
        assertTrue(current.isWiped)
        assertTrue(replacement.isWiped)
    }

    @Test
    fun aDeviceKeyKeyringIsProvenWithAPromptBeforeMovingToAPassphrase() {
        val fakes = fakes(UnlockMethod.DEVICE_KEY)
        val vault = FakeVault(stored = true)
        val presence = FakePresence()

        runBlocking {
            keyringProtection(fakes, vault, presence)
                .change(null, ProtectionChoice.Passphrase(secret("a new passphrase")))
        }

        assertEquals(
            listOf<UnlockPurpose>(UnlockPurpose.Reauthenticate(ReauthenticationScope.ChangeProtection)),
            presence.prompts,
        )
        val calls = fakes.recorder.clientNames()
        assertTrue(calls.indexOf("completeReauth") < calls.indexOf("changeProtectionWithReauth"))
        assertEquals(1, vault.deleted)
    }

    @Test
    fun aWrongCurrentPassphraseChangesNothing() {
        val fakes = fakes(UnlockMethod.PASSPHRASE)
        val vault = FakeVault(stored = false)
        val replacement = secret("a new passphrase")

        try {
            runBlocking {
                keyringProtection(fakes, vault).change(secret("not it at all"), ProtectionChoice.Passphrase(replacement))
            }
            fail("a wrong passphrase must refuse the change")
        } catch (_: DernFailure) {
        }

        assertFalse("changeProtectionWithReauth" in fakes.recorder.clientNames())
        assertEquals(0, vault.deleted)
        assertTrue(replacement.isWiped)
    }

    @Test
    fun noProofMeansNoChange() {
        val fakes = fakes(UnlockMethod.PASSPHRASE)
        val replacement = secret("a new passphrase")

        try {
            runBlocking { keyringProtection(fakes, FakeVault(stored = false)).change(null, ProtectionChoice.Passphrase(replacement)) }
            fail("a passphrase keyring needs its passphrase")
        } catch (_: DernFailure) {
        }

        assertFalse("beginReauth" in fakes.recorder.clientNames())
        assertFalse("changeProtectionWithReauth" in fakes.recorder.clientNames())
        assertTrue(replacement.isWiped)
    }

    @Test
    fun aShortNewPassphraseIsRefusedBeforeAnyProof() {
        val fakes = fakes(UnlockMethod.PASSPHRASE)
        val current = secret(currentPassphrase)

        try {
            runBlocking { keyringProtection(fakes, FakeVault(stored = false)).change(current, ProtectionChoice.Passphrase(secret("short"))) }
            fail("a short passphrase must be refused")
        } catch (e: DernFailure) {
            assertTrue(e.userMessage.contains("8 characters"))
        }

        assertEquals(emptyList<String>(), fakes.recorder.clientNames())
        assertTrue(current.isWiped)
    }

    @Test
    fun changingToTheDeviceKeyCommitsTheNewKeyAndKeepsIt() {
        val fakes = fakes(UnlockMethod.PASSPHRASE)
        val vault = FakeVault(stored = false)

        runBlocking {
            keyringProtection(fakes, vault).change(secret(currentPassphrase), ProtectionChoice.DeviceKey(biometricOnly = false))
        }

        val staged = vault.staged.single()
        assertEquals(1, staged.committed)
        assertEquals(0, staged.rolledBack)
        assertTrue(staged.key.all { it == 0.toByte() })
        assertEquals(0, vault.deleted)
        val sealed = fakes.recorder.clientNames().count { it == "changeProtectionWithReauth" }
        assertEquals(1, sealed)
    }

    @Test
    fun aFailedReSealRollsTheNewDeviceKeyBack() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "unlockMethod" to { _ -> UnlockMethod.PASSPHRASE },
                "completeReauth" to { _ ->
                    academy.rawkode.dern.core.ReauthTicket(ByteArray(16) { 1 }, ReauthScope.CHANGE_PROTECTION)
                },
                "changeProtectionWithReauth" to { _ -> throw DernException.Failed("the keyring could not be sealed") },
            ),
        )
        val vault = FakeVault(stored = false)

        try {
            runBlocking {
                keyringProtection(fakes, vault).change(secret(currentPassphrase), ProtectionChoice.DeviceKey(biometricOnly = true))
            }
            fail("the failure must reach the caller")
        } catch (_: DernFailure) {
        }

        val staged = vault.staged.single()
        assertEquals(0, staged.committed)
        assertEquals(1, staged.rolledBack)
    }

    @Test
    fun theRepositoryReSealsWithExactlyTheChosenPassphrase() {
        var sealedWith: Protection? = null
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "unlockMethod" to { _ -> UnlockMethod.PASSPHRASE },
                "completeReauth" to { _ ->
                    academy.rawkode.dern.core.ReauthTicket(ByteArray(16) { 1 }, ReauthScope.CHANGE_PROTECTION)
                },
                "changeProtectionWithReauth" to { arguments -> sealedWith = arguments[1] as Protection },
            ),
        )

        runBlocking {
            keyringProtection(fakes, FakeVault(stored = false))
                .change(secret(currentPassphrase), ProtectionChoice.Passphrase(secret("a new passphrase")))
        }

        assertEquals("a new passphrase", (sealedWith as Protection.Passphrase).passphrase)
    }
}

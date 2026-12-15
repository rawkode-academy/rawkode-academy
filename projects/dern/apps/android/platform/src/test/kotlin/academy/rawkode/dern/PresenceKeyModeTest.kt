package academy.rawkode.dern

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/**
 * The presence key follows the device key's binding and what the device can
 * do (WP-C4): never a looser key than the device key it vouches for.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PresenceKeyModeTest {
    @get:Rule
    val directory = TemporaryFolder()

    @Test
    fun onApi30AndLaterTheModeFollowsTheDeviceKeyAndTheBiometrics() {
        assertEquals(PresenceKeyMode.PerUse, PresenceKeyMode.choose(biometricOnly = false, strongBiometricAvailable = true))
        assertEquals(PresenceKeyMode.TimeBound, PresenceKeyMode.choose(biometricOnly = false, strongBiometricAvailable = false))
        assertEquals(PresenceKeyMode.PerUseBiometric, PresenceKeyMode.choose(biometricOnly = true, strongBiometricAvailable = true))
        // A biometric-only device key never gets a key the screen lock opens.
        assertEquals(PresenceKeyMode.PerUseBiometric, PresenceKeyMode.choose(biometricOnly = true, strongBiometricAvailable = false))
    }

    @Test
    @Config(sdk = [29])
    fun onApi28And29EveryPresenceKeyIsPerUseBiometric() {
        for (biometricOnly in listOf(true, false)) {
            for (strong in listOf(true, false)) {
                assertEquals(PresenceKeyMode.PerUseBiometric, PresenceKeyMode.choose(biometricOnly, strong))
            }
        }
    }

    @Test
    fun everyModeHasItsOwnAlias() {
        assertEquals(PresenceKeyMode.entries.size, PresenceKeyMode.entries.map { it.alias }.toSet().size)
    }

    @Test
    fun theStoredKeysBindingIsReadFromItsEnvelope() {
        val dir = directory.newFolder("dern")
        assertFalse("no key stored", AndroidKeystoreWrapper.isStoredBiometricOnly(dir))

        File(dir, "keyring.wrap").writeBytes(envelope(flags = 1))
        assertTrue(AndroidKeystoreWrapper.isStoredBiometricOnly(dir))

        File(dir, "keyring.wrap").writeBytes(envelope(flags = 2))
        assertFalse("time-bound, not biometric-only", AndroidKeystoreWrapper.isStoredBiometricOnly(dir))

        File(dir, "keyring.wrap").writeBytes(envelope(flags = 3))
        assertTrue(AndroidKeystoreWrapper.isStoredBiometricOnly(dir))

        // The legacy format (IV length first) predates biometric-only keys.
        File(dir, "keyring.wrap").writeBytes(byteArrayOf(12) + ByteArray(12) + ByteArray(32))
        assertFalse(AndroidKeystoreWrapper.isStoredBiometricOnly(dir))

        // A truncated envelope is not biometric-only, and reading it never throws.
        File(dir, "keyring.wrap").writeBytes("DKW2".toByteArray() + byteArrayOf(0, 40))
        assertFalse(AndroidKeystoreWrapper.isStoredBiometricOnly(dir))
    }

    /** A version 2 wrapped-key envelope, as `AndroidKeystoreWrapper` writes it. */
    private fun envelope(flags: Int): ByteArray {
        val alias = "dern-keyring-v2-test".toByteArray()
        return "DKW2".toByteArray() +
            byteArrayOf(0, alias.size.toByte()) +
            alias +
            byteArrayOf(flags.toByte(), 12) +
            ByteArray(12) +
            ByteArray(48)
    }
}

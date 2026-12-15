package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.UnlockPurpose
import academy.rawkode.dern.keyringDir
import android.app.Application
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Only the operations that show BiometricPrompt need an attached activity:
 * whether a key is stored and deleting it work while none is attached.
 */
@RunWith(AndroidJUnit4::class)
class KeystoreDeviceKeyVaultTest {
    private val application: Application = ApplicationProvider.getApplicationContext()

    @Test
    fun theStoredKeyIsReadAndDeletedWithoutAnActivity() {
        val vault = KeystoreDeviceKeyVault(application, ActivityHost())
        val wrapped = File(keyringDir(application), "keyring.wrap")
        wrapped.delete()
        assertFalse(vault.stored)

        wrapped.parentFile!!.mkdirs()
        wrapped.writeBytes(byteArrayOf(1, 2, 3))
        assertTrue(vault.stored)

        vault.deleteStoredKey()
        assertFalse(wrapped.exists())
        assertFalse(vault.stored)
    }

    @Test
    fun aPromptStillNeedsAnAttachedActivity() {
        val vault = KeystoreDeviceKeyVault(application, ActivityHost())
        try {
            runBlocking { vault.unwrap(UnlockPurpose.Unlock) }
            fail("a prompt needs an activity")
        } catch (_: DernFailure.Failed) {
        }
    }
}

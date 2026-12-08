package academy.rawkode.dern

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.suspendCancellableCoroutine
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** Gets the keyring's key. The view model asks; the activity shows the prompt. */
interface DeviceKeys {
    /** Whether this phone has a fingerprint, face or screen lock that can guard a key. */
    val available: Boolean

    /** Whether a wrapped key is already stored. */
    val stored: Boolean

    /** Makes a new 32-byte key, wraps it, and returns it after the user authenticates. */
    suspend fun create(): ByteArray

    /** Unwraps the stored key after the user authenticates. */
    suspend fun unwrap(): ByteArray
}

/**
 * The keyring's 32-byte key, wrapped by an AES-256-GCM key in the Android
 * Keystore (in StrongBox where the phone has one). The Keystore key never
 * leaves the secure hardware and only works right after a strong biometric
 * check or, on Android 11 and later, the screen lock. Dern's own keys are
 * post-quantum and the hardware does not support them, so the Keystore
 * guards the key that seals them instead.
 */
class KeystoreKey(val activity: FragmentActivity, dir: File) : DeviceKeys {
    private val file = File(dir, "keyring.wrap")

    override val available: Boolean
        get() = BiometricManager.from(activity).canAuthenticate(authenticators()) ==
            BiometricManager.BIOMETRIC_SUCCESS

    override val stored: Boolean
        get() = file.exists()

    override suspend fun create(): ByteArray {
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, newWrappingKey())
        val authed = authenticate(cipher, "Protect Dern", "Confirm it's you to protect this phone's keys")
        val sealed = authed.doFinal(key)
        file.parentFile?.mkdirs()
        val tmp = File(file.path + ".tmp")
        tmp.writeBytes(byteArrayOf(authed.iv.size.toByte()) + authed.iv + sealed)
        tmp.renameTo(file)
        return key
    }

    override suspend fun unwrap(): ByteArray {
        val raw = file.readBytes()
        val ivLength = raw[0].toInt()
        val iv = raw.copyOfRange(1, 1 + ivLength)
        val sealed = raw.copyOfRange(1 + ivLength, raw.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.DECRYPT_MODE, wrappingKey(), GCMParameterSpec(128, iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw IllegalStateException(
                "This phone's screen lock was removed, so its key for Dern is gone. " +
                    "Clear Dern's storage in the phone's settings, then pair it again or use the recovery kit.",
                e,
            )
        }
        return authenticate(cipher, "Unlock Dern", null).doFinal(sealed)
    }

    private fun keyStore() = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun wrappingKey(): SecretKey =
        keyStore().getKey(ALIAS, null) as? SecretKey
            ?: throw IllegalStateException("Dern's Keystore key is missing; set the phone up again")

    private fun newWrappingKey(): SecretKey {
        keyStore().deleteEntry(ALIAS)
        return try {
            generate(strongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P)
        } catch (e: StrongBoxUnavailableException) {
            generate(strongBox = false)
        }
    }

    private fun generate(strongBox: Boolean): SecretKey {
        val spec = KeyGenParameterSpec.Builder(
            ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            // Adding a fingerprint later must not lock the user out.
            .setInvalidatedByBiometricEnrollment(false)
            .setUnlockedDeviceRequired(true)
            .setIsStrongBoxBacked(strongBox)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    // Every use needs a fresh check.
                    setUserAuthenticationParameters(
                        0,
                        KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                    )
                } else {
                    @Suppress("DEPRECATION")
                    setUserAuthenticationValidityDurationSeconds(-1)
                }
            }
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
            .apply { init(spec) }
            .generateKey()
    }

    private suspend fun authenticate(cipher: Cipher, title: String, subtitle: String?): Cipher =
        suspendCancellableCoroutine { cont ->
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        val c = result.cryptoObject?.cipher
                        if (c != null) cont.resume(c)
                        else cont.resumeWithException(IllegalStateException("no cipher after authentication"))
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        cont.resumeWithException(IllegalStateException(errString.toString()))
                    }
                },
            )
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .apply { subtitle?.let { setSubtitle(it) } }
                .setAllowedAuthenticators(authenticators())
                .apply { if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) setNegativeButtonText("Cancel") }
                .build()
            prompt.authenticate(info, BiometricPrompt.CryptoObject(cipher))
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
        }

    private companion object {
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "dern-keyring"
        const val TRANSFORMATION = "AES/GCM/NoPadding"

        /** Screen-lock fallback with a crypto object needs Android 11. */
        fun authenticators(): Int =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) BIOMETRIC_STRONG or DEVICE_CREDENTIAL
            else BIOMETRIC_STRONG
    }
}

/** Where the wrapped key lives, beside the keyring. */
fun keyringDir(context: Context): File = File(context.filesDir, "dern")

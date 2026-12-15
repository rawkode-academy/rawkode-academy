package academy.rawkode.dern

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/**
 * How the presence key asks for the user, matching what the device key on
 * the same device can do (WP-C4).
 */
enum class PresenceKeyMode(internal val alias: String) {
    /** Per use, a strong biometric or the screen lock (API 30+). */
    PerUse("dern-presence-v1-per-use"),

    /**
     * Per use, strong biometrics only: a biometric-only device key, or any
     * device on API 28–29, where the screen lock cannot authorise a per-use
     * key. Invalidated by a new biometric enrolment, like the device key.
     */
    PerUseBiometric("dern-presence-v1-biometric"),

    /**
     * API 30+ without class-3 biometrics: a key the screen lock opens for
     * 15 s, signed with immediately after its own prompt.
     */
    TimeBound("dern-presence-v1-time-bound"),
    ;

    companion object {
        /** The mode for a device key that is [biometricOnly], on this device. */
        fun choose(biometricOnly: Boolean, strongBiometricAvailable: Boolean): PresenceKeyMode = when {
            biometricOnly -> PerUseBiometric
            Build.VERSION.SDK_INT < Build.VERSION_CODES.R -> PerUseBiometric
            strongBiometricAvailable -> PerUse
            else -> TimeBound
        }
    }
}

/** The presence key was invalidated (a new biometric enrolment) or is gone: enrol a new one. */
class PresenceKeyInvalidatedException(message: String, cause: Throwable? = null) :
    IllegalStateException(message, cause)

/** A presence key's public half, and whether it was made by this call. */
class KeystorePresencePublicKey(
    /** The X.509 `SubjectPublicKeyInfo` of the P-256 key. */
    val encoded: ByteArray,
    /** True when no key of this mode existed, so Rust has not seen this one. */
    val created: Boolean,
)

/**
 * The device's presence key (WP-C4): a non-exportable P-256 key in the
 * Android Keystore, StrongBox when the device has one, that signs only after
 * a fresh BiometricPrompt. Its public half is sealed in the keyring, so Rust
 * can check that a re-authentication came from a person at this device
 * rather than from a key the app already held.
 *
 * Every [sign] prompts: a per-use key through a [BiometricPrompt.CryptoObject]
 * wrapping the [Signature], a time-bound key with the prompt immediately
 * before the signature. Nothing is cached.
 */
class AndroidPresenceKey(private val activity: FragmentActivity) {
    /**
     * Signs [message] with the presence key for [mode] after a fresh prompt
     * titled [title]. Returns a DER P-256 ECDSA signature over SHA-256.
     * Throws [PresenceKeyInvalidatedException] when the key is gone or the
     * platform invalidated it.
     */
    suspend fun sign(mode: PresenceKeyMode, message: ByteArray, title: String, subtitle: String?): ByteArray {
        val privateKey = runCatching { keyStore().getKey(mode.alias, null) as? PrivateKey }.getOrNull()
            ?: throw PresenceKeyInvalidatedException(MISSING_TEXT)
        val signature = Signature.getInstance(SIGNATURE_ALGORITHM)
        try {
            signature.initSign(privateKey)
        } catch (e: KeyPermanentlyInvalidatedException) {
            deleteAll()
            throw PresenceKeyInvalidatedException(INVALIDATED_TEXT, e)
        }
        val biometricOnly = mode == PresenceKeyMode.PerUseBiometric
        return when (mode) {
            PresenceKeyMode.TimeBound -> {
                prompt(title, subtitle, biometricOnly, cryptoObject = null)
                signature.update(message)
                signature.sign()
            }
            PresenceKeyMode.PerUse, PresenceKeyMode.PerUseBiometric -> {
                val unlocked = prompt(title, subtitle, biometricOnly, BiometricPrompt.CryptoObject(signature))
                    ?.signature
                    ?: throw IllegalStateException("The prompt succeeded without unlocking the key. Try again.")
                unlocked.update(message)
                unlocked.sign()
            }
        }
    }

    private suspend fun prompt(
        title: String,
        subtitle: String?,
        biometricOnly: Boolean,
        cryptoObject: BiometricPrompt.CryptoObject?,
    ): BiometricPrompt.CryptoObject? = withContext(Dispatchers.Main.immediate) {
        suspendCancellableCoroutine { continuation ->
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (continuation.isActive) continuation.resume(result.cryptoObject)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (continuation.isActive) {
                            continuation.resumeWithException(IllegalStateException(errString.toString()))
                        }
                    }
                },
            )
            val allowed = if (biometricOnly || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
                BIOMETRIC_STRONG
            } else {
                BIOMETRIC_STRONG or DEVICE_CREDENTIAL
            }
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .apply { subtitle?.let { setSubtitle(it) } }
                .setConfirmationRequired(true)
                .setAllowedAuthenticators(allowed)
                .apply { if ((allowed and DEVICE_CREDENTIAL) == 0) setNegativeButtonText("Cancel") }
                .build()
            if (cryptoObject != null) prompt.authenticate(info, cryptoObject) else prompt.authenticate(info)
            continuation.invokeOnCancellation { prompt.cancelAuthentication() }
        }
    }

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val SIGNATURE_ALGORITHM = "SHA256withECDSA"
        private const val TIME_BOUND_SECONDS = 15
        private const val MISSING_TEXT = "The key that confirms it is you is missing."
        private const val INVALIDATED_TEXT = "Biometrics changed and invalidated the key that confirms it is you."

        private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

        /**
         * The public key of the presence key for [mode], made (without a prompt)
         * when none exists. Keys of the other modes are deleted, so the device
         * holds one presence key. Needs no activity.
         */
        fun publicKey(mode: PresenceKeyMode): KeystorePresencePublicKey {
            val keyStore = keyStore()
            val existing = runCatching { keyStore.getCertificate(mode.alias)?.publicKey }.getOrNull()
            if (existing != null) return KeystorePresencePublicKey(existing.encoded, created = false)
            for (other in PresenceKeyMode.entries) {
                runCatching { keyStore.deleteEntry(other.alias) }
            }
            val pair = generate(mode, strongBox = true)
                ?: generate(mode, strongBox = false)
                ?: throw IllegalStateException("This device could not make a key to confirm it is you.")
            return KeystorePresencePublicKey(pair.public.encoded, created = true)
        }

        /**
         * The public key of the presence key for [mode] when the device has
         * one, without making one or touching keys of other modes: for a
         * sheet that only uses a key the app already enrolled. Needs no
         * activity.
         */
        fun existingPublicKey(mode: PresenceKeyMode): ByteArray? =
            runCatching { keyStore().getCertificate(mode.alias)?.publicKey?.encoded }.getOrNull()

        private fun generate(mode: PresenceKeyMode, strongBox: Boolean): java.security.KeyPair? {
            val builder = KeyGenParameterSpec.Builder(mode.alias, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setUserAuthenticationRequired(true)
                .setInvalidatedByBiometricEnrollment(mode == PresenceKeyMode.PerUseBiometric)
                .setIsStrongBoxBacked(strongBox)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                when (mode) {
                    PresenceKeyMode.PerUse -> builder.setUserAuthenticationParameters(
                        0,
                        KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                    )
                    PresenceKeyMode.PerUseBiometric -> builder.setUserAuthenticationParameters(
                        0,
                        KeyProperties.AUTH_BIOMETRIC_STRONG,
                    )
                    PresenceKeyMode.TimeBound -> builder.setUserAuthenticationParameters(
                        TIME_BOUND_SECONDS,
                        KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                    )
                }
            } else {
                // API 28–29: a per-use key is a biometric one.
                @Suppress("DEPRECATION")
                builder.setUserAuthenticationValidityDurationSeconds(-1)
            }
            return try {
                KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, KEYSTORE)
                    .apply { initialize(builder.build()) }
                    .generateKeyPair()
            } catch (e: StrongBoxUnavailableException) {
                runCatching { keyStore().deleteEntry(mode.alias) }
                if (strongBox) null else throw e
            } catch (e: java.security.ProviderException) {
                // Some StrongBox implementations refuse EC keys with a provider error.
                runCatching { keyStore().deleteEntry(mode.alias) }
                if (strongBox) null else throw e
            }
        }

        /** Deletes every presence key. Needs no activity. */
        fun deleteAll() {
            runCatching {
                val keyStore = keyStore()
                for (mode in PresenceKeyMode.entries) {
                    runCatching { keyStore.deleteEntry(mode.alias) }
                }
            }
        }

        /** The presence key mode for a device key that is [biometricOnly], on this device. */
        fun mode(context: Context, biometricOnly: Boolean): PresenceKeyMode =
            PresenceKeyMode.choose(biometricOnly, AndroidKeystoreWrapper.isStrongBiometricAvailable(context))
    }
}

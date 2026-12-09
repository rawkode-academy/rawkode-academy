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
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.KeyStore
import java.security.ProviderException
import java.security.SecureRandom
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** A newly generated Keystore-wrapped key staged until keyring save succeeds. */
class StagedDeviceKey(
    val key: ByteArray,
    private val onCommit: () -> Unit,
    private val onRollback: () -> Unit,
) {
    private var finalized = false

    /** Promotes the staged wrapped key file and retires the previous Keystore entry. */
    fun commit() {
        if (finalized) return
        finalized = true
        onCommit()
    }

    /** Discards the staged wrapped key and new Keystore alias without touching existing keys. */
    fun rollback() {
        if (finalized) return
        finalized = true
        key.fill(0)
        onRollback()
    }
}

/** Gets the keyring's key. The view model asks; the activity shows the prompt. */
interface DeviceKeys {
    /** Whether this phone has a fingerprint, face or screen lock that can guard a key. */
    val available: Boolean

    /** Whether a strong biometric (fingerprint / class 3 face) is enrolled. */
    val strongBiometricAvailable: Boolean

    /** Whether a wrapped key is already stored. */
    val stored: Boolean

    /**
     * Makes a new 32-byte key, wraps it under a staged Keystore alias after
     * user authentication, and returns [StagedDeviceKey] so the caller only
     * commits after saving the keyring.
     */
    suspend fun create(invalidateOnNewBiometric: Boolean = false): StagedDeviceKey

    /** Unwraps the stored key after the user authenticates. */
    suspend fun unwrap(): ByteArray

    /** Removes any stored wrapped key file and its Android Keystore alias. */
    fun clear()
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

    override val strongBiometricAvailable: Boolean
        get() = BiometricManager.from(activity).canAuthenticate(BIOMETRIC_STRONG) ==
            BiometricManager.BIOMETRIC_SUCCESS

    override val stored: Boolean
        get() = file.exists()

    override suspend fun create(invalidateOnNewBiometric: Boolean): StagedDeviceKey {
        val biometricOnly = invalidateOnNewBiometric && strongBiometricAvailable
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val newAlias = "$ALIAS_PREFIX-${UUID.randomUUID()}"
        val tmp = File(file.path + ".tmp")
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, newWrappingKey(newAlias, biometricOnly))
            val authed = authenticate(
                cipher = cipher,
                title = "Protect Dern",
                subtitle = "Confirm it's you to protect this phone's keys",
                biometricOnly = biometricOnly,
            )
            val sealed = authed.doFinal(key)
            val envelope = encodeEnvelope(newAlias, biometricOnly, authed.iv, sealed)
            file.parentFile?.mkdirs()
            tmp.writeBytes(envelope)
            return StagedDeviceKey(
                key = key,
                onCommit = {
                    val oldAlias = runCatching {
                        if (file.exists()) parseEnvelope(file.readBytes()).alias else null
                    }.getOrNull()
                    if (!tmp.renameTo(file)) {
                        tmp.copyTo(file, overwrite = true)
                        tmp.delete()
                    }
                    if (oldAlias != null && oldAlias != newAlias) {
                        runCatching { keyStore().deleteEntry(oldAlias) }
                    }
                },
                onRollback = {
                    tmp.delete()
                    runCatching { keyStore().deleteEntry(newAlias) }
                },
            )
        } catch (t: Throwable) {
            key.fill(0)
            tmp.delete()
            runCatching { keyStore().deleteEntry(newAlias) }
            throw t
        }
    }

    override suspend fun unwrap(): ByteArray {
        val raw = file.readBytes()
        val envelope = parseEnvelope(raw)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.DECRYPT_MODE, wrappingKey(envelope.alias), GCMParameterSpec(128, envelope.iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw IllegalStateException(
                "This phone's biometrics or screen lock changed, so its key for Dern was invalidated. " +
                    "Clear Dern's storage in the phone's settings, then pair it again or use the recovery kit.",
                e,
            )
        }
        return authenticate(
            cipher = cipher,
            title = "Unlock Dern",
            subtitle = null,
            biometricOnly = envelope.biometricOnly,
        ).doFinal(envelope.sealed)
    }

    /**
     * Performs a fresh hardware-backed [BiometricPrompt.CryptoObject] user
     * verification check for WebAuthn ceremonies (`UV=1`). Returns `true` only
     * when the Android Keystore cipher is unlocked by user authentication in
     * this ceremony.
     */
    suspend fun verifyUserWithCrypto(title: String, subtitle: String?): Boolean {
        if (!available) return false
        val cipher = prepareUvCipher()
        val authed = authenticate(
            cipher = cipher,
            title = title,
            subtitle = subtitle,
            biometricOnly = false,
        )
        val nonce = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val sealed = authed.doFinal(nonce)
        nonce.fill(0)
        return sealed.isNotEmpty()
    }

    private fun prepareUvCipher(): Cipher {
        val ks = keyStore()
        val existing = runCatching { ks.getKey(UV_ALIAS, null) as? SecretKey }.getOrNull()
        if (existing != null) {
            try {
                return Cipher.getInstance(TRANSFORMATION).apply {
                    init(Cipher.ENCRYPT_MODE, existing)
                }
            } catch (_: KeyPermanentlyInvalidatedException) {
                runCatching { ks.deleteEntry(UV_ALIAS) }
            } catch (_: Exception) {
                runCatching { ks.deleteEntry(UV_ALIAS) }
            }
        }
        val fresh = newWrappingKey(UV_ALIAS, biometricOnly = false)
        return Cipher.getInstance(TRANSFORMATION).apply {
            init(Cipher.ENCRYPT_MODE, fresh)
        }
    }

    private fun keyStore() = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun wrappingKey(alias: String): SecretKey =
        keyStore().getKey(alias, null) as? SecretKey
            ?: throw IllegalStateException("Dern's Keystore key is missing; set the phone up again")

    private fun newWrappingKey(alias: String, biometricOnly: Boolean): SecretKey {
        runCatching { keyStore().deleteEntry(alias) }
        val wantStrongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
        if (!wantStrongBox) return generate(alias, strongBox = false, biometricOnly = biometricOnly)
        return try {
            generate(alias, strongBox = true, biometricOnly = biometricOnly)
        } catch (e: StrongBoxUnavailableException) {
            generate(alias, strongBox = false, biometricOnly = biometricOnly)
        } catch (e: ProviderException) {
            // Some devices report StrongBox unavailability or HAL errors via ProviderException.
            generate(alias, strongBox = false, biometricOnly = biometricOnly)
        }
    }

    private fun generate(alias: String, strongBox: Boolean, biometricOnly: Boolean): SecretKey {
        val spec = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(biometricOnly)
            .setUnlockedDeviceRequired(true)
            .setIsStrongBoxBacked(strongBox)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    val authTypes = if (biometricOnly) {
                        KeyProperties.AUTH_BIOMETRIC_STRONG
                    } else {
                        KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
                    }
                    // Every use needs a fresh check.
                    setUserAuthenticationParameters(0, authTypes)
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

    private suspend fun authenticate(
        cipher: Cipher,
        title: String,
        subtitle: String?,
        biometricOnly: Boolean,
    ): Cipher = suspendCancellableCoroutine { cont ->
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
        val allowed = if (biometricOnly) BIOMETRIC_STRONG else authenticators()
        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .apply { subtitle?.let { setSubtitle(it) } }
            .setConfirmationRequired(true)
            .setAllowedAuthenticators(allowed)
            .apply {
                if (biometricOnly || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
                    setNegativeButtonText("Cancel")
                }
            }
            .build()
        prompt.authenticate(info, BiometricPrompt.CryptoObject(cipher))
        cont.invokeOnCancellation { prompt.cancelAuthentication() }
    }

    private data class WrappedEnvelope(
        val alias: String,
        val biometricOnly: Boolean,
        val iv: ByteArray,
        val sealed: ByteArray,
    )

    private fun encodeEnvelope(alias: String, biometricOnly: Boolean, iv: ByteArray, sealed: ByteArray): ByteArray {
        val aliasBytes = alias.toByteArray(Charsets.UTF_8)
        require(aliasBytes.size in 1..256) { "invalid Keystore alias length" }
        require(iv.size in MIN_IV_LEN..MAX_IV_LEN) { "invalid GCM IV length" }
        val out = ByteArrayOutputStream(8 + aliasBytes.size + iv.size + sealed.size)
        out.write(MAGIC_V2)
        out.write((aliasBytes.size ushr 8) and 0xFF)
        out.write(aliasBytes.size and 0xFF)
        out.write(aliasBytes)
        out.write(if (biometricOnly) 1 else 0)
        out.write(iv.size)
        out.write(iv)
        out.write(sealed)
        return out.toByteArray()
    }

    private fun parseEnvelope(raw: ByteArray): WrappedEnvelope {
        if (raw.size >= MAGIC_V2.size && raw.copyOfRange(0, MAGIC_V2.size).contentEquals(MAGIC_V2)) {
            if (raw.size < MAGIC_V2.size + 4 + MIN_IV_LEN + MIN_GCM_TAG_BYTES) {
                throw IllegalStateException("Corrupted wrapped key file.")
            }
            var offset = MAGIC_V2.size
            val aliasLen = ((raw[offset].toUByte().toInt()) shl 8) or raw[offset + 1].toUByte().toInt()
            offset += 2
            if (aliasLen !in 1..256 || offset + aliasLen + 2 > raw.size) {
                throw IllegalStateException("Corrupted wrapped key alias.")
            }
            val alias = raw.copyOfRange(offset, offset + aliasLen).toString(Charsets.UTF_8)
            offset += aliasLen
            val flags = raw[offset].toUByte().toInt()
            offset += 1
            val biometricOnly = (flags and 1) != 0
            val ivLength = raw[offset].toUByte().toInt()
            offset += 1
            if (ivLength !in MIN_IV_LEN..MAX_IV_LEN || offset + ivLength + MIN_GCM_TAG_BYTES > raw.size) {
                throw IllegalStateException("Corrupted wrapped key IV or ciphertext.")
            }
            val iv = raw.copyOfRange(offset, offset + ivLength)
            val sealed = raw.copyOfRange(offset + ivLength, raw.size)
            return WrappedEnvelope(alias, biometricOnly, iv, sealed)
        }

        // Legacy v1 envelope: [ivLen][iv][sealed] under LEGACY_ALIAS.
        if (raw.isEmpty()) {
            throw IllegalStateException("Corrupted wrapped key file.")
        }
        val ivLength = raw[0].toUByte().toInt()
        if (ivLength !in MIN_IV_LEN..MAX_IV_LEN || 1 + ivLength + MIN_GCM_TAG_BYTES > raw.size) {
            throw IllegalStateException("Corrupted wrapped key file.")
        }
        val iv = raw.copyOfRange(1, 1 + ivLength)
        val sealed = raw.copyOfRange(1 + ivLength, raw.size)
        return WrappedEnvelope(LEGACY_ALIAS, biometricOnly = false, iv = iv, sealed = sealed)
    }

    override fun clear() {
        clearStored(file.parentFile ?: return)
    }

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val LEGACY_ALIAS = "dern-keyring"
        private const val ALIAS_PREFIX = "dern-keyring-v2"
        private const val UV_ALIAS = "dern-uv-v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private val MAGIC_V2 = byteArrayOf('D'.code.toByte(), 'K'.code.toByte(), 'W'.code.toByte(), '2'.code.toByte())
        private const val MIN_IV_LEN = 12
        private const val MAX_IV_LEN = 16
        private const val MIN_GCM_TAG_BYTES = 16

        /** Removes any wrapped key file and Dern Android Keystore aliases under [dir]. */
        fun clearStored(dir: File) {
            val wrapFile = File(dir, "keyring.wrap")
            val tmpFile = File(wrapFile.path + ".tmp")
            val storedAlias = runCatching {
                if (wrapFile.exists()) parseAliasOrNull(wrapFile.readBytes()) else null
            }.getOrNull()
            runCatching { wrapFile.delete() }
            runCatching { tmpFile.delete() }
            runCatching {
                val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
                if (storedAlias != null) {
                    runCatching { ks.deleteEntry(storedAlias) }
                }
                runCatching { ks.deleteEntry(LEGACY_ALIAS) }
                runCatching { ks.deleteEntry(UV_ALIAS) }
                runCatching {
                    val aliases = ks.aliases()
                    while (aliases.hasMoreElements()) {
                        val alias = aliases.nextElement()
                        if (alias.startsWith(ALIAS_PREFIX)) {
                            runCatching { ks.deleteEntry(alias) }
                        }
                    }
                }
            }
        }

        private fun parseAliasOrNull(raw: ByteArray): String? {
            if (raw.size >= MAGIC_V2.size + 4 && raw.copyOfRange(0, MAGIC_V2.size).contentEquals(MAGIC_V2)) {
                var offset = MAGIC_V2.size
                val aliasLen = ((raw[offset].toUByte().toInt()) shl 8) or raw[offset + 1].toUByte().toInt()
                offset += 2
                if (aliasLen in 1..256 && offset + aliasLen <= raw.size) {
                    return raw.copyOfRange(offset, offset + aliasLen).toString(Charsets.UTF_8)
                }
            }
            return null
        }

        /** Screen-lock fallback with a crypto object needs Android 11. */
        private fun authenticators(): Int =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) BIOMETRIC_STRONG or DEVICE_CREDENTIAL
            else BIOMETRIC_STRONG
    }
}

/** Where the wrapped key lives, beside the keyring. */
fun keyringDir(context: Context): File = File(context.filesDir, "dern")

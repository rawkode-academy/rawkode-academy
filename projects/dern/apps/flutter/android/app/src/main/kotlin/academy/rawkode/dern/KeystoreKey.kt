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

internal class StagedKey(
    val key: ByteArray,
    private val commitFn: () -> Unit,
    private val rollbackFn: () -> Unit,
) {
    private var finalized = false

    fun commit() {
        if (finalized) return
        finalized = true
        commitFn()
    }

    fun rollback() {
        if (finalized) return
        finalized = true
        key.fill(0)
        rollbackFn()
    }
}

/**
 * Shared Android Keystore + StrongBox AES-256-GCM device key wrapper and
 * hardware-backed [BiometricPrompt.CryptoObject] user verification (`UV=1`)
 * helper reusable across [MainActivity], [AutofillActivity],
 * [AutofillSaveActivity], [CredentialCreateActivity], and [CredentialGetActivity].
 */
internal class AndroidKeystoreWrapper(
    private val activity: FragmentActivity,
    dir: File,
) {
    private val file = File(dir, "keyring.wrap")

    val available: Boolean
        get() = BiometricManager.from(activity).canAuthenticate(authenticators()) ==
            BiometricManager.BIOMETRIC_SUCCESS

    val strongBiometricAvailable: Boolean
        get() = BiometricManager.from(activity).canAuthenticate(BIOMETRIC_STRONG) ==
            BiometricManager.BIOMETRIC_SUCCESS

    val stored: Boolean
        get() = file.exists()

    suspend fun create(biometricOnly: Boolean): StagedKey {
        val effectiveBiometricOnly = biometricOnly && strongBiometricAvailable
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val alias = "$ALIAS_PREFIX-${UUID.randomUUID()}"
        val tmp = File(file.path + ".tmp")
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, generateKey(alias, effectiveBiometricOnly))
            val authed = authenticate(
                cipher = cipher,
                title = "Protect Dern",
                subtitle = "Confirm your identity to seal keys",
                biometricOnly = effectiveBiometricOnly,
            )
            val sealed = authed.doFinal(key)
            val env = encodeEnvelope(alias, effectiveBiometricOnly, authed.iv, sealed)
            file.parentFile?.mkdirs()
            tmp.writeBytes(env)
            return StagedKey(
                key = key,
                commitFn = {
                    val oldAlias = runCatching {
                        if (file.exists()) parseEnvelope(file.readBytes()).alias else null
                    }.getOrNull()
                    if (!tmp.renameTo(file)) {
                        tmp.copyTo(file, overwrite = true)
                        tmp.delete()
                    }
                    if (oldAlias != null && oldAlias != alias) {
                        runCatching { keyStore().deleteEntry(oldAlias) }
                    }
                },
                rollbackFn = {
                    tmp.delete()
                    runCatching { keyStore().deleteEntry(alias) }
                },
            )
        } catch (t: Throwable) {
            key.fill(0)
            tmp.delete()
            runCatching { keyStore().deleteEntry(alias) }
            throw t
        }
    }

    suspend fun unwrap(): ByteArray {
        if (!file.exists()) {
            throw IllegalStateException("Keystore key missing.")
        }
        val raw = file.readBytes()
        val envelope = parseEnvelope(raw)
        val secretKey = keyStore().getKey(envelope.alias, null) as? SecretKey
            ?: throw IllegalStateException("Keystore key missing.")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, envelope.iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw IllegalStateException("Biometrics changed and invalidated this device key.", e)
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

    fun deleteStoredKey() {
        val storedAlias = runCatching {
            if (file.exists()) parseAliasOrNull(file.readBytes()) else null
        }.getOrNull()
        runCatching { file.delete() }
        runCatching { File(file.path + ".tmp").delete() }
        runCatching {
            val ks = keyStore()
            if (storedAlias != null) {
                runCatching { ks.deleteEntry(storedAlias) }
            }
            runCatching { ks.deleteEntry(LEGACY_ALIAS) }
            runCatching { ks.deleteEntry(UV_ALIAS) }
            val aliases = ks.aliases()
            while (aliases.hasMoreElements()) {
                val alias = aliases.nextElement()
                if (alias.startsWith(ALIAS_PREFIX)) {
                    runCatching { ks.deleteEntry(alias) }
                }
            }
        }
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
        val fresh = generateKey(UV_ALIAS, biometricOnly = false)
        return Cipher.getInstance(TRANSFORMATION).apply {
            init(Cipher.ENCRYPT_MODE, fresh)
        }
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun generateKey(alias: String, biometricOnly: Boolean): SecretKey {
        runCatching { keyStore().deleteEntry(alias) }
        val wantStrongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
        if (!wantStrongBox) return buildKey(alias, strongBox = false, biometricOnly = biometricOnly)
        return try {
            buildKey(alias, strongBox = true, biometricOnly = biometricOnly)
        } catch (_: StrongBoxUnavailableException) {
            buildKey(alias, strongBox = false, biometricOnly = biometricOnly)
        } catch (_: ProviderException) {
            buildKey(alias, strongBox = false, biometricOnly = biometricOnly)
        }
    }

    private fun buildKey(alias: String, strongBox: Boolean, biometricOnly: Boolean): SecretKey {
        val builder = KeyGenParameterSpec.Builder(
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
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val authTypes = if (biometricOnly) {
                KeyProperties.AUTH_BIOMETRIC_STRONG
            } else {
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
            }
            builder.setUserAuthenticationParameters(0, authTypes)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(-1)
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
            .apply { init(builder.build()) }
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
                    else cont.resumeWithException(IllegalStateException("Missing cipher"))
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
        require(aliasBytes.size in 1..256) { "Invalid Keystore alias length" }
        require(iv.size in MIN_IV_LEN..MAX_IV_LEN) { "Invalid GCM IV length" }
        val out = ByteArrayOutputStream(8 + aliasBytes.size + iv.size + sealed.size)
        out.write(MAGIC_V2)
        out.write((aliasBytes.size ushr 8) and 0xff)
        out.write(aliasBytes.size and 0xff)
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
            var off = MAGIC_V2.size
            val aliasLen = ((raw[off].toUByte().toInt()) shl 8) or raw[off + 1].toUByte().toInt()
            off += 2
            if (aliasLen !in 1..256 || off + aliasLen + 2 > raw.size) {
                throw IllegalStateException("Corrupted wrapped key alias.")
            }
            val alias = raw.copyOfRange(off, off + aliasLen).toString(Charsets.UTF_8)
            off += aliasLen
            val biometricOnly = (raw[off].toUByte().toInt() and 1) != 0
            off += 1
            val ivLen = raw[off].toUByte().toInt()
            off += 1
            if (ivLen !in MIN_IV_LEN..MAX_IV_LEN || off + ivLen + MIN_GCM_TAG_BYTES > raw.size) {
                throw IllegalStateException("Corrupted wrapped key IV or ciphertext.")
            }
            val iv = raw.copyOfRange(off, off + ivLen)
            val sealed = raw.copyOfRange(off + ivLen, raw.size)
            return WrappedEnvelope(alias, biometricOnly, iv, sealed)
        }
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

        private fun parseAliasOrNull(raw: ByteArray): String? {
            if (raw.size >= MAGIC_V2.size + 4 && raw.copyOfRange(0, MAGIC_V2.size).contentEquals(MAGIC_V2)) {
                var off = MAGIC_V2.size
                val aliasLen = ((raw[off].toUByte().toInt()) shl 8) or raw[off + 1].toUByte().toInt()
                off += 2
                if (aliasLen in 1..256 && off + aliasLen <= raw.size) {
                    return raw.copyOfRange(off, off + aliasLen).toString(Charsets.UTF_8)
                }
            }
            return null
        }

        private fun authenticators(): Int =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) BIOMETRIC_STRONG or DEVICE_CREDENTIAL
            else BIOMETRIC_STRONG
    }
}

/** Where the wrapped key lives, beside the keyring. */
internal fun keyringDir(context: Context): File = File(context.filesDir, "dern")

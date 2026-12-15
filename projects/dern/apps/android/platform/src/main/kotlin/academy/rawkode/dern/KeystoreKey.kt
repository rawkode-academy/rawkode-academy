package academy.rawkode.dern

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.security.keystore.UserNotAuthenticatedException
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.InvalidKeyException
import java.security.KeyStore
import java.security.ProviderException
import java.security.SecureRandom
import java.util.UUID
import javax.crypto.BadPaddingException
import javax.crypto.Cipher
import javax.crypto.IllegalBlockSizeException
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

class StagedKey(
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
class AndroidKeystoreWrapper(
    private val activity: FragmentActivity,
    private val dir: File,
) {
    private val file = File(dir, WRAPPED_KEY_FILE)

    val available: Boolean
        get() = isAvailable(activity)

    val strongBiometricAvailable: Boolean
        get() = isStrongBiometricAvailable(activity)

    val stored: Boolean
        get() = isStored(dir)

    suspend fun create(biometricOnly: Boolean): StagedKey {
        if (!available) {
            throw IllegalStateException(
                "No screen lock or biometric credential is enrolled on this device. Set up a PIN, pattern, password, or biometric in Android Settings, or choose Local passphrase instead.",
            )
        }
        // Never fall back to a key that the device PIN unlocks and that
        // survives a new biometric enrolment: the user asked for more.
        if (biometricOnly && !strongBiometricAvailable) {
            throw IllegalStateException(
                "This device has no strong (Class 3) biometric enrolled, so the key cannot be bound to your current biometrics. Enrol a strong biometric in Android Settings, or turn off \"Require re-pairing if biometrics change\".",
            )
        }
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val alias = "$ALIAS_PREFIX-${UUID.randomUUID()}"
        val tmp = File(file.path + ".tmp")
        try {
            val sealed = sealNewDeviceKey(
                alias = alias,
                biometricOnly = biometricOnly,
                key = key,
            )
            val env = encodeEnvelope(
                alias = alias,
                biometricOnly = biometricOnly,
                timeBoundAuth = sealed.timeBoundAuth,
                iv = sealed.iv,
                sealed = sealed.sealed,
            )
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

    /**
     * Unwraps the stored device key after a fresh user verification. Both
     * key kinds prompt on every call. [title] and [subtitle] tell the user
     * what the prompt authorises (unlocking, or the operation a
     * re-authentication is for).
     */
    suspend fun unwrap(title: String = UNLOCK_TITLE, subtitle: String? = null): ByteArray {
        if (!file.exists()) {
            throw IllegalStateException("Keystore key missing.")
        }
        val raw = file.readBytes()
        val envelope = parseEnvelope(raw)
        val secretKey = keyStore().getKey(envelope.alias, null) as? SecretKey
            ?: throw IllegalStateException("Keystore key missing.")
        return if (envelope.timeBoundAuth) {
            unwrapTimeBound(secretKey, envelope, title, subtitle)
        } else {
            unwrapAuthPerOp(secretKey, envelope, title, subtitle)
        }
    }

    /**
     * Performs a fresh hardware-backed [BiometricPrompt.CryptoObject] user
     * verification check for WebAuthn ceremonies (`UV=1`). Returns `true` only
     * when the Android Keystore cipher is unlocked by user authentication in
     * this ceremony.
     */
    suspend fun verifyUserWithCrypto(title: String, subtitle: String?): Boolean {
        if (!available) return false
        val preferTimeBound =
            !strongBiometricAvailable && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
        if (!preferTimeBound) {
            val cipher = try {
                prepareUvCipher()
            } catch (t: Throwable) {
                if (isKeystoreAuthFailure(t)) {
                    runCatching { keyStore().deleteEntry(UV_ALIAS) }
                    null
                } else {
                    throw t
                }
            }
            if (cipher != null) {
                val nonce = ByteArray(16).also { SecureRandom().nextBytes(it) }
                try {
                    val authed = authenticate(
                        cipher = cipher,
                        title = title,
                        subtitle = subtitle,
                        biometricOnly = false,
                    )
                    val sealed = authed.doFinal(nonce)
                    return sealed.isNotEmpty()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: BiometricPromptException) {
                    throw e
                } catch (t: Throwable) {
                    if (!isKeystoreAuthFailure(t)) throw t
                    runCatching { keyStore().deleteEntry(UV_ALIAS) }
                    return verifyUserTimeBound(title, subtitle, alreadyAuthenticated = true)
                } finally {
                    nonce.fill(0)
                }
            }
        }
        return verifyUserTimeBound(title, subtitle, alreadyAuthenticated = false)
    }

    fun deleteStoredKey() {
        deleteStoredKey(dir)
    }

    private suspend fun sealNewDeviceKey(
        alias: String,
        biometricOnly: Boolean,
        key: ByteArray,
    ): SealedKeyResult {
        val preferTimeBound =
            !biometricOnly && !strongBiometricAvailable && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
        if (!preferTimeBound) {
            val initCipher = try {
                prepareAuthPerOpEncryptCipher(alias, biometricOnly)
            } catch (t: Throwable) {
                if (isKeystoreAuthFailure(t)) {
                    runCatching { keyStore().deleteEntry(alias) }
                    null
                } else {
                    throw t
                }
            }
            if (initCipher != null) {
                try {
                    val authed = authenticate(
                        cipher = initCipher,
                        title = "Protect Dern",
                        subtitle = "Confirm your identity to seal keys",
                        biometricOnly = biometricOnly,
                    )
                    val sealed = authed.doFinal(key)
                    return SealedKeyResult(
                        iv = authed.iv,
                        sealed = sealed,
                        timeBoundAuth = false,
                    )
                } catch (e: CancellationException) {
                    throw e
                } catch (e: BiometricPromptException) {
                    throw e
                } catch (t: Throwable) {
                    if (!isKeystoreAuthFailure(t)) throw t
                    runCatching { keyStore().deleteEntry(alias) }
                    return sealWithTimeBoundKey(
                        alias = alias,
                        biometricOnly = biometricOnly,
                        key = key,
                        title = "Protect Dern",
                        subtitle = "Confirm your identity to seal keys",
                        alreadyAuthenticated = true,
                    )
                }
            }
        }
        return sealWithTimeBoundKey(
            alias = alias,
            biometricOnly = biometricOnly,
            key = key,
            title = "Protect Dern",
            subtitle = "Confirm your identity to seal keys",
            alreadyAuthenticated = false,
        )
    }

    private suspend fun sealWithTimeBoundKey(
        alias: String,
        biometricOnly: Boolean,
        key: ByteArray,
        title: String,
        subtitle: String?,
        alreadyAuthenticated: Boolean,
    ): SealedKeyResult {
        runCatching { keyStore().deleteEntry(alias) }
        val secretKey = buildKey(
            alias = alias,
            strongBox = false,
            biometricOnly = biometricOnly,
            authValiditySeconds = TIME_BOUND_AUTH_SECONDS,
        )
        if (alreadyAuthenticated) {
            try {
                val cipher = Cipher.getInstance(TRANSFORMATION).apply {
                    init(Cipher.ENCRYPT_MODE, secretKey)
                }
                val sealed = cipher.doFinal(key)
                return SealedKeyResult(iv = cipher.iv, sealed = sealed, timeBoundAuth = true)
            } catch (t: Throwable) {
                if (!isKeystoreAuthFailure(t)) throw t
            }
        }
        authenticateWithoutCrypto(
            title = title,
            subtitle = subtitle,
            biometricOnly = biometricOnly,
        )
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION).apply {
                init(Cipher.ENCRYPT_MODE, secretKey)
            }
            val sealed = cipher.doFinal(key)
            return SealedKeyResult(iv = cipher.iv, sealed = sealed, timeBoundAuth = true)
        } catch (t: Throwable) {
            if (isKeystoreAuthFailure(t)) {
                throw IllegalStateException(
                    "Android Keystore rejected the authentication token. Retry with your screen lock PIN/pattern/password, check Android lock-screen settings, or choose Local passphrase.",
                    t,
                )
            }
            throw t
        }
    }

    private suspend fun unwrapTimeBound(
        secretKey: SecretKey,
        envelope: WrappedEnvelope,
        title: String,
        subtitle: String?,
    ): ByteArray {
        authenticateWithoutCrypto(
            title = title,
            subtitle = subtitle,
            biometricOnly = envelope.biometricOnly,
        )
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, envelope.iv))
            return cipher.doFinal(envelope.sealed)
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw IllegalStateException("Biometrics changed and invalidated this device key.", e)
        } catch (t: Throwable) {
            if (isKeystoreAuthFailure(t)) {
                throw IllegalStateException(
                    "Android Keystore rejected the authentication token. Retry with your screen lock PIN/pattern/password or recover this account if biometrics changed.",
                    t,
                )
            }
            throw t
        }
    }

    private suspend fun unwrapAuthPerOp(
        secretKey: SecretKey,
        envelope: WrappedEnvelope,
        title: String,
        subtitle: String?,
    ): ByteArray {
        repeat(2) { attempt ->
            val cipher = Cipher.getInstance(TRANSFORMATION)
            try {
                cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, envelope.iv))
            } catch (e: KeyPermanentlyInvalidatedException) {
                throw IllegalStateException("Biometrics changed and invalidated this device key.", e)
            } catch (_: UserNotAuthenticatedException) {
                return unwrapTimeBound(secretKey, envelope, title, subtitle)
            }
            try {
                return authenticate(
                    cipher = cipher,
                    title = title,
                    subtitle = subtitle,
                    biometricOnly = envelope.biometricOnly,
                ).doFinal(envelope.sealed)
            } catch (e: CancellationException) {
                throw e
            } catch (e: BiometricPromptException) {
                throw e
            } catch (t: Throwable) {
                if (attempt == 0 && isPrunedOperationError(t)) {
                    return@repeat
                }
                throw t
            }
        }
        throw IllegalStateException("Failed to unlock Keystore key.")
    }

    private suspend fun verifyUserTimeBound(
        title: String,
        subtitle: String?,
        alreadyAuthenticated: Boolean,
    ): Boolean {
        val ks = keyStore()
        var existing = runCatching { ks.getKey(UV_TIME_BOUND_ALIAS, null) as? SecretKey }.getOrNull()
        if (existing == null) {
            existing = buildKey(
                alias = UV_TIME_BOUND_ALIAS,
                strongBox = false,
                biometricOnly = false,
                authValiditySeconds = TIME_BOUND_AUTH_SECONDS,
            )
        }
        val nonce = ByteArray(16).also { SecureRandom().nextBytes(it) }
        try {
            if (alreadyAuthenticated) {
                val ok = runCatching {
                    val cipher = Cipher.getInstance(TRANSFORMATION).apply {
                        init(Cipher.ENCRYPT_MODE, existing)
                    }
                    cipher.doFinal(nonce).isNotEmpty()
                }.getOrNull()
                if (ok == true) return true
            }
            authenticateWithoutCrypto(
                title = title,
                subtitle = subtitle,
                biometricOnly = false,
            )
            var secretKey = existing
            return try {
                val cipher = Cipher.getInstance(TRANSFORMATION).apply {
                    init(Cipher.ENCRYPT_MODE, secretKey)
                }
                cipher.doFinal(nonce).isNotEmpty()
            } catch (_: KeyPermanentlyInvalidatedException) {
                runCatching { ks.deleteEntry(UV_TIME_BOUND_ALIAS) }
                secretKey = buildKey(
                    alias = UV_TIME_BOUND_ALIAS,
                    strongBox = false,
                    biometricOnly = false,
                    authValiditySeconds = TIME_BOUND_AUTH_SECONDS,
                )
                val cipher = Cipher.getInstance(TRANSFORMATION).apply {
                    init(Cipher.ENCRYPT_MODE, secretKey)
                }
                cipher.doFinal(nonce).isNotEmpty()
            }
        } finally {
            nonce.fill(0)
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
        return prepareAuthPerOpEncryptCipher(UV_ALIAS, biometricOnly = false)
    }

    private fun prepareAuthPerOpEncryptCipher(alias: String, biometricOnly: Boolean): Cipher {
        runCatching { keyStore().deleteEntry(alias) }
        val wantStrongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
        if (wantStrongBox) {
            try {
                val sbKey = buildKey(
                    alias = alias,
                    strongBox = true,
                    biometricOnly = biometricOnly,
                    authValiditySeconds = 0,
                )
                return Cipher.getInstance(TRANSFORMATION).apply {
                    init(Cipher.ENCRYPT_MODE, sbKey)
                }
            } catch (t: Throwable) {
                if (t !is StrongBoxUnavailableException && !isKeystoreAuthFailure(t)) {
                    throw t
                }
                runCatching { keyStore().deleteEntry(alias) }
            }
        }
        val teeKey = buildKey(
            alias = alias,
            strongBox = false,
            biometricOnly = biometricOnly,
            authValiditySeconds = 0,
        )
        return Cipher.getInstance(TRANSFORMATION).apply {
            init(Cipher.ENCRYPT_MODE, teeKey)
        }
    }

    private fun buildKey(
        alias: String,
        strongBox: Boolean,
        biometricOnly: Boolean,
        authValiditySeconds: Int,
    ): SecretKey {
        val builder = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(biometricOnly)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            builder.setIsStrongBoxBacked(strongBox)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val authTypes = if (biometricOnly) {
                KeyProperties.AUTH_BIOMETRIC_STRONG
            } else {
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
            }
            builder.setUserAuthenticationParameters(authValiditySeconds, authTypes)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(
                if (authValiditySeconds > 0) authValiditySeconds else -1,
            )
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
            .apply { init(builder.build()) }
            .generateKey()
    }

    private fun buildPromptInfo(
        title: String,
        subtitle: String?,
        biometricOnly: Boolean,
    ): BiometricPrompt.PromptInfo {
        val allowed = if (biometricOnly) BIOMETRIC_STRONG else authenticators()
        return BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .apply { subtitle?.let { setSubtitle(it) } }
            .setConfirmationRequired(true)
            .setAllowedAuthenticators(allowed)
            .apply {
                if ((allowed and DEVICE_CREDENTIAL) == 0) {
                    setNegativeButtonText("Cancel")
                }
            }
            .build()
    }

    private suspend fun authenticate(
        cipher: Cipher,
        title: String,
        subtitle: String?,
        biometricOnly: Boolean,
    ): Cipher = withContext(Dispatchers.Main.immediate) {
        suspendCancellableCoroutine { cont ->
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (!cont.isActive) return
                        val c = result.cryptoObject?.cipher
                        if (c != null) {
                            cont.resume(c)
                        } else {
                            cont.resumeWithException(
                                IllegalStateException(
                                    "Biometric authentication succeeded without unlocking the cipher.",
                                ),
                            )
                        }
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (!cont.isActive) return
                        cont.resumeWithException(
                            BiometricPromptException(errorCode, errString.toString()),
                        )
                    }
                },
            )
            val info = buildPromptInfo(title, subtitle, biometricOnly)
            prompt.authenticate(info, BiometricPrompt.CryptoObject(cipher))
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
        }
    }

    private suspend fun authenticateWithoutCrypto(
        title: String,
        subtitle: String?,
        biometricOnly: Boolean,
    ) = withContext(Dispatchers.Main.immediate) {
        suspendCancellableCoroutine<Unit> { cont ->
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (!cont.isActive) return
                        cont.resume(Unit)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (!cont.isActive) return
                        cont.resumeWithException(
                            BiometricPromptException(errorCode, errString.toString()),
                        )
                    }
                },
            )
            val info = buildPromptInfo(title, subtitle, biometricOnly)
            prompt.authenticate(info)
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
        }
    }

    private fun isKeystoreAuthFailure(t: Throwable): Boolean {
        if (
            t is CancellationException ||
            t is BiometricPromptException ||
            t is KeyPermanentlyInvalidatedException
        ) {
            return false
        }
        var cur: Throwable? = t
        var depth = 0
        while (cur != null && depth < 8) {
            if (cur is BiometricPromptException || cur is KeyPermanentlyInvalidatedException) {
                return false
            }
            if (
                cur is UserNotAuthenticatedException ||
                cur is IllegalBlockSizeException ||
                cur is BadPaddingException ||
                cur is ProviderException ||
                cur is InvalidKeyException ||
                cur.javaClass.name == "android.security.KeyStoreException"
            ) {
                return true
            }
            val msg = cur.message.orEmpty()
            if (
                msg.contains("not authenticated", ignoreCase = true) ||
                msg.contains("KEY_USER_NOT_AUTHENTICATED", ignoreCase = true) ||
                msg.contains("INVALID_OPERATION_HANDLE", ignoreCase = true) ||
                msg.contains("Pruned", ignoreCase = true) ||
                msg.contains("Missing cipher", ignoreCase = true) ||
                msg.contains("without unlocking the cipher", ignoreCase = true)
            ) {
                return true
            }
            cur = cur.cause
            depth += 1
        }
        return false
    }

    private fun isPrunedOperationError(t: Throwable): Boolean {
        var cur: Throwable? = t
        var depth = 0
        while (cur != null && depth < 8) {
            val msg = cur.message.orEmpty()
            if (
                msg.contains("INVALID_OPERATION_HANDLE", ignoreCase = true) ||
                msg.contains("Pruned", ignoreCase = true)
            ) {
                return true
            }
            cur = cur.cause
            depth += 1
        }
        return false
    }

    private class BiometricPromptException(
        val errorCode: Int,
        message: String,
    ) : IllegalStateException(message)

    private class SealedKeyResult(
        val iv: ByteArray,
        val sealed: ByteArray,
        val timeBoundAuth: Boolean,
    )

    private data class WrappedEnvelope(
        val alias: String,
        val biometricOnly: Boolean,
        val timeBoundAuth: Boolean,
        val iv: ByteArray,
        val sealed: ByteArray,
    )

    private fun encodeEnvelope(
        alias: String,
        biometricOnly: Boolean,
        timeBoundAuth: Boolean,
        iv: ByteArray,
        sealed: ByteArray,
    ): ByteArray {
        val aliasBytes = alias.toByteArray(Charsets.UTF_8)
        require(aliasBytes.size in 1..256) { "Invalid Keystore alias length" }
        require(iv.size in MIN_IV_LEN..MAX_IV_LEN) { "Invalid GCM IV length" }
        val flags =
            (if (biometricOnly) FLAG_BIOMETRIC_ONLY else 0) or
                (if (timeBoundAuth) FLAG_TIME_BOUND_AUTH else 0)
        val out = ByteArrayOutputStream(8 + aliasBytes.size + iv.size + sealed.size)
        out.write(MAGIC_V2)
        out.write((aliasBytes.size ushr 8) and 0xff)
        out.write(aliasBytes.size and 0xff)
        out.write(aliasBytes)
        out.write(flags)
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
            val flags = raw[off].toUByte().toInt()
            val biometricOnly = (flags and FLAG_BIOMETRIC_ONLY) != 0
            val timeBoundAuth = (flags and FLAG_TIME_BOUND_AUTH) != 0
            off += 1
            val ivLen = raw[off].toUByte().toInt()
            off += 1
            if (ivLen !in MIN_IV_LEN..MAX_IV_LEN || off + ivLen + MIN_GCM_TAG_BYTES > raw.size) {
                throw IllegalStateException("Corrupted wrapped key IV or ciphertext.")
            }
            val iv = raw.copyOfRange(off, off + ivLen)
            val sealed = raw.copyOfRange(off + ivLen, raw.size)
            return WrappedEnvelope(alias, biometricOnly, timeBoundAuth, iv, sealed)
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
        return WrappedEnvelope(
            alias = LEGACY_ALIAS,
            biometricOnly = false,
            timeBoundAuth = false,
            iv = iv,
            sealed = sealed,
        )
    }

    companion object {
        /** The prompt title of a plain unlock. */
        const val UNLOCK_TITLE = "Unlock Dern"
        private const val WRAPPED_KEY_FILE = "keyring.wrap"
        private const val KEYSTORE = "AndroidKeyStore"
        private const val LEGACY_ALIAS = "dern-keyring"
        private const val ALIAS_PREFIX = "dern-keyring-v2"
        private const val UV_ALIAS = "dern-uv-v1"
        private const val UV_TIME_BOUND_ALIAS = "dern-uv-tb-v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private val MAGIC_V2 = byteArrayOf('D'.code.toByte(), 'K'.code.toByte(), 'W'.code.toByte(), '2'.code.toByte())
        private const val FLAG_BIOMETRIC_ONLY = 1
        private const val FLAG_TIME_BOUND_AUTH = 2
        private const val TIME_BOUND_AUTH_SECONDS = 15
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

        private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

        /** Whether a wrapped key is stored in [dir]. Needs no activity. */
        fun isStored(dir: File): Boolean = File(dir, WRAPPED_KEY_FILE).exists()

        /**
         * Whether the key stored in [dir] is bound to strong biometrics only,
         * so the presence key must be too. Needs no activity; `false` when no
         * readable key is stored.
         */
        fun isStoredBiometricOnly(dir: File): Boolean {
            val raw = runCatching { File(dir, WRAPPED_KEY_FILE).readBytes() }.getOrNull() ?: return false
            if (raw.size < MAGIC_V2.size + 4 || !raw.copyOfRange(0, MAGIC_V2.size).contentEquals(MAGIC_V2)) {
                return false
            }
            val aliasLen = ((raw[MAGIC_V2.size].toUByte().toInt()) shl 8) or raw[MAGIC_V2.size + 1].toUByte().toInt()
            val flagsOffset = MAGIC_V2.size + 2 + aliasLen
            if (aliasLen !in 1..256 || flagsOffset >= raw.size) return false
            return (raw[flagsOffset].toUByte().toInt() and FLAG_BIOMETRIC_ONLY) != 0
        }

        /** Whether a screen lock or a strong biometric is enrolled. Any [context] will do. */
        fun isAvailable(context: Context): Boolean =
            BiometricManager.from(context).canAuthenticate(authenticators()) ==
                BiometricManager.BIOMETRIC_SUCCESS

        /** Whether a class 3 biometric is enrolled. Any [context] will do. */
        fun isStrongBiometricAvailable(context: Context): Boolean =
            BiometricManager.from(context).canAuthenticate(BIOMETRIC_STRONG) ==
                BiometricManager.BIOMETRIC_SUCCESS

        /**
         * Deletes the wrapped key in [dir] and every Dern Keystore entry,
         * the presence key included.
         * Needs no activity, so a post-operation hook can run it while none
         * is attached.
         */
        fun deleteStoredKey(dir: File) {
            val file = File(dir, WRAPPED_KEY_FILE)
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
                runCatching { ks.deleteEntry(UV_TIME_BOUND_ALIAS) }
                val aliases = ks.aliases()
                while (aliases.hasMoreElements()) {
                    val alias = aliases.nextElement()
                    if (alias.startsWith(ALIAS_PREFIX)) {
                        runCatching { ks.deleteEntry(alias) }
                    }
                }
            }
            // The presence key vouches for this device key's user; it goes with it.
            AndroidPresenceKey.deleteAll()
        }
    }
}

/** Where the wrapped key lives, beside the keyring. */
fun keyringDir(context: Context): File = File(context.filesDir, "dern")

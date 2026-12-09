package academy.rawkode.dern

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.KeyStore
import java.security.MessageDigest
import java.security.ProviderException
import java.security.SecureRandom
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

internal interface DernNativeDispatcher {
    suspend fun dispatch(call: MethodCall): Any?
}

internal class DernSessionExpiredException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

internal class DernBridgeFailedException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

/**
 * Platform MethodChannel handler for `academy.rawkode.dern/bridge`.
 *
 * Provides:
 * - Android Keystore + StrongBox AES-256-GCM device key wrapping gated by
 *   [BiometricPrompt.CryptoObject].
 * - Sensitive clipboard copies (`ClipDescription.EXTRA_IS_SENSITIVE`) with
 *   60-second automatic wipe.
 * - Chrome Custom Tabs sign-in URL launching for ATProto OAuth flows.
 * - Compile-time typed dispatch into `academy.rawkode.dern.core.DernClient`
 *   via [DernNativeDispatcher] (`src/uniffi/kotlin` when bundled, or
 *   `src/stub/kotlin` otherwise).
 */
class DernBridgePlugin(
    private val activity: FragmentActivity,
) : MethodChannel.MethodCallHandler {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val handler = Handler(Looper.getMainLooper())
    private val dataDir = File(activity.filesDir, "dern")
    private val keystore = AndroidKeystoreWrapper(activity, dataDir)
    private val dispatcher: DernNativeDispatcher by lazy {
        createNativeDispatcher(
            activity = activity,
            dataDir = dataDir,
            keystore = keystore,
            openUrl = ::openSignInUrl,
            onLock = ::clearSensitiveClipboardNow,
        )
    }

    private var sensitiveClipDigest: ByteArray? = null
    private var clipDeadlineMs: Long = 0L
    private var clearClipRunnable: Runnable? = null

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "copyToClipboard" -> {
                val text = call.argument<String>("text") ?: ""
                val sensitive = call.argument<Boolean>("sensitive") ?: false
                val ttlSecs = (call.argument<Number>("ttlSeconds")?.toLong() ?: 60L).coerceAtLeast(5L)
                copySensitive(text, sensitive, ttlSecs * 1000L)
                result.success(null)
            }
            "clearClipboard" -> {
                clearSensitiveClipboardNow()
                result.success(null)
            }
            else -> {
                scope.launch {
                    try {
                        val value = dispatcher.dispatch(call)
                        result.success(value)
                    } catch (e: UnsupportedOperationException) {
                        result.error("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: DernSessionExpiredException) {
                        result.error("SESSION_EXPIRED", e.message ?: "Session expired", null)
                    } catch (e: DernBridgeFailedException) {
                        val msg = e.message ?: "Operation failed"
                        val code = if (msg.contains("session expired", ignoreCase = true)) {
                            "SESSION_EXPIRED"
                        } else {
                            "DERN_ERROR"
                        }
                        result.error(code, msg, null)
                    } catch (e: Exception) {
                        val msg = e.message ?: e.javaClass.simpleName
                        val code = if (
                            e.javaClass.name == "academy.rawkode.dern.core.DernException\$SessionExpired" ||
                            msg.contains("session expired", ignoreCase = true)
                        ) {
                            "SESSION_EXPIRED"
                        } else {
                            "DERN_ERROR"
                        }
                        result.error(code, msg, null)
                    }
                }
            }
        }
    }

    internal fun openSignInUrl(url: String) {
        val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
        if (!uri.scheme.equals("https", ignoreCase = true)) return
        handler.post {
            if (activity.isFinishing || activity.isDestroyed) return@post
            runCatching {
                CustomTabsIntent.Builder().build().launchUrl(activity, uri)
            }.recoverCatching {
                activity.startActivity(Intent(Intent.ACTION_VIEW, uri))
            }
        }
    }

    private fun copySensitive(value: String, sensitive: Boolean, ttlMs: Long) {
        val clipboard = activity.getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText("Dern", value)
        if (sensitive) {
            clip.description.extras = PersistableBundle().apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                } else {
                    putBoolean("android.content.extra.IS_SENSITIVE", true)
                }
            }
        }
        clipboard.setPrimaryClip(clip)
        if (sensitive) {
            sensitiveClipDigest = sha256(value)
            clipDeadlineMs = SystemClock.elapsedRealtime() + ttlMs
            clearClipRunnable?.let { handler.removeCallbacks(it) }
            val r = Runnable { clearClipboardIfExpired() }
            clearClipRunnable = r
            handler.postDelayed(r, ttlMs)
        }
    }

    fun onResume() {
        clearClipboardIfExpired()
    }

    fun clearClipboardIfExpired() {
        val deadline = clipDeadlineMs
        if (deadline > 0L && SystemClock.elapsedRealtime() >= deadline) {
            clearSensitiveClipboardNow()
        }
    }

    private fun clearSensitiveClipboardNow() {
        val expected = sensitiveClipDigest ?: return
        sensitiveClipDigest = null
        clipDeadlineMs = 0L
        clearClipRunnable?.let { handler.removeCallbacks(it) }
        clearClipRunnable = null
        val clipboard = activity.getSystemService(ClipboardManager::class.java) ?: return
        val clip = runCatching { clipboard.primaryClip }.getOrNull()
        val shouldClear = if (clip != null && clip.itemCount > 0) {
            val txt = clip.getItemAt(0).text?.toString()
            txt != null && MessageDigest.isEqual(sha256(txt), expected)
        } else {
            true
        }
        if (shouldClear) {
            runCatching { clipboard.clearPrimaryClip() }
        }
    }

    private fun sha256(value: String): ByteArray =
        MessageDigest.getInstance("SHA-256").digest(value.toByteArray(Charsets.UTF_8))

    fun dispose() {
        clearClipRunnable?.let { handler.removeCallbacks(it) }
        scope.cancel()
    }

    companion object {
        const val CHANNEL_NAME = "academy.rawkode.dern/bridge"
    }
}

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

internal class AndroidKeystoreWrapper(
    private val activity: FragmentActivity,
    dir: File,
) {
    private val file = File(dir, "keyring.wrap")

    val stored: Boolean
        get() = file.exists()

    suspend fun create(biometricOnly: Boolean): StagedKey {
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val alias = "$ALIAS_PREFIX-${UUID.randomUUID()}"
        val tmp = File(file.path + ".tmp")
        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, generateKey(alias, biometricOnly))
            val authed = authenticate(cipher, "Protect Dern", "Confirm your identity to seal keys", biometricOnly)
            val sealed = authed.doFinal(key)
            val env = encodeEnvelope(alias, biometricOnly, authed.iv, sealed)
            file.parentFile?.mkdirs()
            tmp.writeBytes(env)
            return StagedKey(
                key = key,
                commitFn = {
                    val oldAlias = runCatching {
                        if (file.exists()) parseAlias(file.readBytes()) else null
                    }.getOrNull()
                    if (!tmp.renameTo(file)) {
                        tmp.copyTo(file, overwrite = true)
                        tmp.delete()
                    }
                    if (oldAlias != null && oldAlias != alias) {
                        runCatching {
                            val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
                            ks.deleteEntry(oldAlias)
                        }
                    }
                },
                rollbackFn = {
                    tmp.delete()
                    runCatching {
                        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
                        ks.deleteEntry(alias)
                    }
                },
            )
        } catch (t: Throwable) {
            key.fill(0)
            tmp.delete()
            runCatching {
                val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
                ks.deleteEntry(alias)
            }
            throw t
        }
    }

    suspend fun unwrap(): ByteArray {
        if (!file.exists()) {
            throw IllegalStateException("Keystore key missing.")
        }
        val raw = file.readBytes()
        if (raw.size < 8) {
            throw IllegalStateException("Corrupted wrapped key file.")
        }
        var off = 4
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
        if (ivLen !in 12..16 || off + ivLen + 16 > raw.size) {
            throw IllegalStateException("Corrupted wrapped key IV or ciphertext.")
        }
        val iv = raw.copyOfRange(off, off + ivLen)
        val sealed = raw.copyOfRange(off + ivLen, raw.size)
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        val secretKey = ks.getKey(alias, null) as? SecretKey
            ?: throw IllegalStateException("Keystore key missing.")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw IllegalStateException("Biometrics changed and invalidated this device key.", e)
        }
        return authenticate(cipher, "Unlock Dern", null, biometricOnly).doFinal(sealed)
    }

    fun deleteStoredKey() {
        val storedAlias = runCatching {
            if (file.exists()) parseAlias(file.readBytes()) else null
        }.getOrNull()
        runCatching { file.delete() }
        runCatching { File(file.path + ".tmp").delete() }
        runCatching {
            val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
            if (storedAlias != null) {
                runCatching { ks.deleteEntry(storedAlias) }
            }
            val aliases = ks.aliases()
            while (aliases.hasMoreElements()) {
                val alias = aliases.nextElement()
                if (alias.startsWith(ALIAS_PREFIX)) {
                    runCatching { ks.deleteEntry(alias) }
                }
            }
        }
    }

    private fun parseAlias(raw: ByteArray): String? {
        if (raw.size < 8) return null
        var off = 4
        val aliasLen = ((raw[off].toUByte().toInt()) shl 8) or raw[off + 1].toUByte().toInt()
        off += 2
        if (aliasLen !in 1..256 || off + aliasLen > raw.size) return null
        return raw.copyOfRange(off, off + aliasLen).toString(Charsets.UTF_8)
    }

    private fun generateKey(alias: String, biometricOnly: Boolean): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        runCatching { ks.deleteEntry(alias) }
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
        val allowed = if (biometricOnly) {
            BIOMETRIC_STRONG
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            BIOMETRIC_STRONG or DEVICE_CREDENTIAL
        } else {
            BIOMETRIC_STRONG
        }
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

    private fun encodeEnvelope(alias: String, biometricOnly: Boolean, iv: ByteArray, sealed: ByteArray): ByteArray {
        val aliasBytes = alias.toByteArray(Charsets.UTF_8)
        val out = ByteArrayOutputStream(8 + aliasBytes.size + iv.size + sealed.size)
        out.write(byteArrayOf('D'.code.toByte(), 'K'.code.toByte(), 'W'.code.toByte(), '2'.code.toByte()))
        out.write((aliasBytes.size ushr 8) and 0xff)
        out.write(aliasBytes.size and 0xff)
        out.write(aliasBytes)
        out.write(if (biometricOnly) 1 else 0)
        out.write(iv.size)
        out.write(iv)
        out.write(sealed)
        return out.toByteArray()
    }

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val ALIAS_PREFIX = "dern-keyring-v2"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
    }
}

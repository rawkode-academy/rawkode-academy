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
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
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

/**
 * Platform MethodChannel handler for `academy.rawkode.dern/bridge`.
 *
 * Provides:
 * - Android Keystore + StrongBox AES-256-GCM device key wrapping gated by
 *   [BiometricPrompt.CryptoObject].
 * - Sensitive clipboard copies (`ClipDescription.EXTRA_IS_SENSITIVE`) with
 *   60-second automatic wipe.
 * - Dynamic dispatch into `academy.rawkode.dern.core.DernClient` UniFFI bindings
 *   when bundled by `scripts/flutter.sh --with-rust-android`.
 */
class DernBridgePlugin(
    private val activity: FragmentActivity,
) : MethodChannel.MethodCallHandler {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val handler = Handler(Looper.getMainLooper())
    private val keystore = AndroidKeystoreWrapper(activity, File(activity.filesDir, "dern"))

    private var sensitiveClipDigest: ByteArray? = null
    private var clipDeadlineMs: Long = 0L
    private var clearClipRunnable: Runnable? = null

    private val rustClient: Any? by lazy {
        runCatching {
            val clazz = Class.forName("academy.rawkode.dern.core.DernClient")
            val ctor = clazz.getConstructor(String::class.java)
            ctor.newInstance(File(activity.filesDir, "dern").path)
        }.getOrNull()
    }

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
                        val value = dispatchToRust(call)
                        result.success(value)
                    } catch (e: UnsupportedOperationException) {
                        result.error("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: Exception) {
                        val msg = e.message ?: e.javaClass.simpleName
                        val code = if (msg.contains("session expired", ignoreCase = true)) {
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

    private suspend fun dispatchToRust(call: MethodCall): Any? {
        val client = rustClient ?: throw UnsupportedOperationException(
            "Rust dern_mobile native library is not bundled in this APK. " +
                "Build with `scripts/flutter.sh --with-rust-android` or use Preview Sandbox.",
        )

        return when (call.method) {
            "status" -> {
                val st = invokeSuspend(client, "status")
                when (st?.toString()?.uppercase()) {
                    "UNLOCKED" -> "unlocked"
                    "LOCKED" -> "locked"
                    else -> "notSetUp"
                }
            }
            "unlockMethod" -> {
                val um = invokeSuspend(client, "unlockMethod")
                when (um?.toString()?.uppercase()) {
                    "PASSPHRASE" -> "passphrase"
                    "DEVICE_KEY" -> "deviceKey"
                    else -> null
                }
            }
            "lock" -> {
                invokeSuspend(client, "lock")
                clearSensitiveClipboardNow()
                null
            }
            "unlock" -> {
                val protMap = call.argument<Map<String, Any?>>("protection") ?: emptyMap()
                val prot = buildProtection(protMap)
                val acc = invokeSuspend(client, "unlock", prot)
                accountMap(acc)
            }
            "changeProtection" -> {
                val protMap = call.argument<Map<String, Any?>>("protection") ?: emptyMap()
                val prot = buildProtection(protMap)
                invokeSuspend(client, "changeProtection", prot)
                null
            }
            "account" -> accountMap(invokeSuspend(client, "account"))
            "trustAnchor" -> invokeSuspend(client, "trustAnchor")?.toString() ?: ""
            "previewPurgePds" -> pdsPurgeMap(invokeSuspend(client, "previewPurgePds"))
            "purgePdsAndReset" -> {
                val confirmDid = call.argument<String>("confirmDid") ?: ""
                val wipeLocal = call.argument<Boolean>("wipeLocal") ?: true
                val res = invokeSuspend(client, "purgePdsAndReset", confirmDid, wipeLocal)
                if (wipeLocal) keystore.deleteStoredKey()
                pdsPurgeMap(res)
            }
            "previewPurgePdsWithSignIn" -> {
                val handle = call.argument<String>("handle") ?: ""
                val listener = createSignInListenerProxy()
                pdsPurgeMap(invokeSuspend(client, "previewPurgePdsWithSignIn", handle, listener))
            }
            "purgePdsWithSignIn" -> {
                val handle = call.argument<String>("handle") ?: ""
                val confirmDid = call.argument<String>("confirmDid") ?: ""
                val listener = createSignInListenerProxy()
                pdsPurgeMap(invokeSuspend(client, "purgePdsWithSignIn", handle, confirmDid, listener))
            }
            "exportPasskeysCxfAuthorized" -> {
                val vault = call.argument<String>("vault")
                val authMap = call.argument<Map<String, Any?>>("auth") ?: emptyMap()
                val acknowledged = authMap["acknowledgedRisk"] as? Boolean ?: false
                val prot = buildProtectionFromReauth(authMap)
                invokeSuspend(client, "exportPasskeysCxf", vault, prot, acknowledged)?.toString() ?: ""
            }
            "exportPlaintextAuthorized" -> {
                val format = call.argument<String>("format") ?: "csv"
                val authMap = call.argument<Map<String, Any?>>("auth") ?: emptyMap()
                val acknowledged = authMap["acknowledgedRisk"] as? Boolean ?: false
                val prot = buildProtectionFromReauth(authMap)
                val res = invokeSuspend(client, "exportPlaintextReauth", format, prot, acknowledged)
                mapOf(
                    "format" to readField(res, "format")?.toString(),
                    "contents" to readField(res, "contents")?.toString(),
                    "securityWarning" to readField(res, "securityWarning")?.toString(),
                )
            }
            "vaults" -> (invokeSuspend(client, "vaults") as? List<*>)?.map { vaultMap(it) } ?: emptyList<Any>()
            "cachedVaults" -> (invokeSuspend(client, "cachedVaults") as? List<*>)?.map { vaultMap(it) } ?: emptyList<Any>()
            "syncVault" -> vaultMap(invokeSuspend(client, "syncVault", call.argument<String>("vault") ?: ""))
            "createVault" -> vaultMap(
                invokeSuspend(
                    client,
                    "createVault",
                    call.argument<String>("name") ?: "",
                    call.argument<Boolean>("personal") ?: false,
                ),
            )
            "items" -> (invokeSuspend(client, "items", call.argument<String>("vault") ?: "") as? List<*>)
                ?.map { itemSummaryMap(it) } ?: emptyList<Any>()
            "archivedItems" -> (invokeSuspend(client, "archivedItems", call.argument<String>("vault") ?: "") as? List<*>)
                ?.map { itemSummaryMap(it) } ?: emptyList<Any>()
            "trashedItems" -> (invokeSuspend(client, "trashedItems", call.argument<String>("vault") ?: "") as? List<*>)
                ?.map { itemSummaryMap(it) } ?: emptyList<Any>()
            "trashItem" -> {
                invokeSuspend(
                    client,
                    "trashItem",
                    call.argument<String>("vault") ?: "",
                    call.argument<String>("nameOrId") ?: "",
                )
                null
            }
            "restoreTrashedItem" -> {
                invokeSuspend(
                    client,
                    "restoreTrashedItem",
                    call.argument<String>("vault") ?: "",
                    call.argument<String>("nameOrId") ?: "",
                )
                null
            }
            "purgeTrashedItem" -> {
                invokeSuspend(
                    client,
                    "purgeTrashedItem",
                    call.argument<String>("vault") ?: "",
                    call.argument<String>("nameOrId") ?: "",
                )
                null
            }
            else -> throw UnsupportedOperationException("Unsupported native bridge method: ${call.method}")
        }
    }

    private suspend fun buildProtectionFromReauth(authMap: Map<String, Any?>): Any {
        val pass = authMap["reauthPassphrase"] as? String
        if (!pass.isNullOrEmpty() && !keystore.stored) {
            return buildProtection(mapOf("kind" to "passphrase", "passphrase" to pass))
        }
        return if (keystore.stored) {
            buildProtection(mapOf("kind" to "deviceKey"))
        } else {
            buildProtection(mapOf("kind" to "passphrase", "passphrase" to (pass ?: "")))
        }
    }

    private suspend fun buildProtection(protMap: Map<String, Any?>): Any {
        val kind = protMap["kind"] as? String ?: "passphrase"
        return if (kind == "deviceKey") {
            val keyBytes = if (keystore.stored) {
                keystore.unwrap()
            } else {
                val staged = keystore.create(protMap["invalidateOnNewBiometric"] as? Boolean ?: false)
                staged.commit()
                staged.key
            }
            val cls = Class.forName("academy.rawkode.dern.core.Protection\$DeviceKey")
            cls.getConstructor(ByteArray::class.java).newInstance(keyBytes)
        } else {
            val pass = protMap["passphrase"] as? String ?: ""
            val cls = Class.forName("academy.rawkode.dern.core.Protection\$Passphrase")
            cls.getConstructor(String::class.java).newInstance(pass)
        }
    }

    private fun createSignInListenerProxy(): Any {
        val listenerCls = Class.forName("academy.rawkode.dern.core.SignInListener")
        return java.lang.reflect.Proxy.newProxyInstance(
            listenerCls.classLoader,
            arrayOf(listenerCls),
        ) { _, method, args ->
            if (method.name == "openSignIn" && args != null && args.isNotEmpty()) {
                val url = args[0]?.toString() ?: ""
                if (url.startsWith("https://")) {
                    handler.post {
                        runCatching {
                            activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                        }
                    }
                }
            }
            null
        }
    }

    private suspend fun invokeSuspend(target: Any, name: String, vararg args: Any?): Any? {
        val methods = target.javaClass.methods.filter {
            it.name == name && it.parameterCount == args.size + 1
        }
        val method = methods.firstOrNull()
            ?: throw UnsupportedOperationException("UniFFI method $name(${args.size}) not found")
        return suspendCancellableCoroutine { cont ->
            val continuation = object : kotlin.coroutines.Continuation<Any?> {
                override val context = cont.context
                override fun resumeWith(result: Result<Any?>) {
                    cont.resumeWith(result)
                }
            }
            try {
                val callArgs = arrayOfNulls<Any?>(args.size + 1)
                System.arraycopy(args, 0, callArgs, 0, args.size)
                callArgs[args.size] = continuation
                val res = method.invoke(target, *callArgs)
                if (res != kotlin.coroutines.intrinsics.COROUTINE_SUSPENDED) {
                    cont.resume(res)
                }
            } catch (e: java.lang.reflect.InvocationTargetException) {
                cont.resumeWithException(e.targetException ?: e)
            } catch (t: Throwable) {
                cont.resumeWithException(t)
            }
        }
    }

    private fun readField(obj: Any?, name: String): Any? {
        if (obj == null) return null
        val getterName = "get" + name.replaceFirstChar { it.uppercaseChar() }
        val method = runCatching { obj.javaClass.getMethod(getterName) }.getOrNull()
        if (method != null) return method.invoke(obj)
        return runCatching { obj.javaClass.getField(name).get(obj) }.getOrNull()
    }

    private fun toIntCompat(v: Any?): Int = when (v) {
        is Int -> v
        is UInt -> v.toInt()
        is Number -> v.toInt()
        else -> 0
    }

    private fun toLongCompat(v: Any?): Long = when (v) {
        is Long -> v
        is ULong -> v.toLong()
        is UInt -> v.toLong()
        is Number -> v.toLong()
        else -> 0L
    }

    private fun accountMap(acc: Any?): Map<String, Any?> = mapOf(
        "did" to readField(acc, "did")?.toString(),
        "deviceId" to readField(acc, "deviceId")?.toString(),
        "deviceName" to readField(acc, "deviceName")?.toString(),
    )

    private fun pdsPurgeMap(summary: Any?): Map<String, Any?> = mapOf(
        "did" to readField(summary, "did")?.toString(),
        "publicRecordCount" to toIntCompat(readField(summary, "publicRecordCount")),
        "ownedVaultSpaces" to (readField(summary, "ownedVaultSpaces") as? List<*>),
        "pairingSpaces" to (readField(summary, "pairingSpaces") as? List<*>),
        "sharedVaultSpaces" to (readField(summary, "sharedVaultSpaces") as? List<*>),
        "spaceRecordCount" to toIntCompat(readField(summary, "spaceRecordCount")),
    )

    private fun vaultMap(v: Any?): Map<String, Any?> = mapOf(
        "reference" to readField(v, "reference")?.toString(),
        "name" to readField(v, "name")?.toString(),
        "owner" to readField(v, "owner")?.toString(),
        "itemCount" to toIntCompat(readField(v, "itemCount")),
        "warnings" to (readField(v, "warnings") as? List<*> ?: emptyList<String>()),
        "role" to readField(v, "role")?.toString(),
    )

    private fun itemSummaryMap(i: Any?): Map<String, Any?> = mapOf(
        "itemId" to readField(i, "itemId")?.toString(),
        "name" to readField(i, "name")?.toString(),
        "kind" to readField(i, "kind")?.toString(),
        "needsRotation" to (readField(i, "needsRotation") as? Boolean ?: false),
        "tags" to (readField(i, "tags") as? List<*> ?: emptyList<String>()),
        "favorite" to (readField(i, "favorite") as? Boolean ?: false),
        "archived" to (readField(i, "archived") as? Boolean ?: false),
        "trashed" to (readField(i, "trashed") as? Boolean ?: false),
        "hasTotp" to (readField(i, "hasTotp") as? Boolean ?: false),
        "hasPasskey" to (readField(i, "hasPasskey") as? Boolean ?: false),
        "updatedAt" to toLongCompat(readField(i, "updatedAt")),
    )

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

private class StagedKey(
    val key: ByteArray,
    private val commitFn: () -> Unit,
) {
    fun commit() = commitFn()
}

private class AndroidKeystoreWrapper(
    private val activity: FragmentActivity,
    dir: File,
) {
    private val file = File(dir, "keyring.wrap")

    val stored: Boolean
        get() = file.exists()

    suspend fun create(biometricOnly: Boolean): StagedKey {
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val alias = "dern-keyring-v2-${UUID.randomUUID()}"
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, generateKey(alias, biometricOnly))
        val authed = authenticate(cipher, "Protect Dern", "Confirm your identity to seal keys", biometricOnly)
        val sealed = authed.doFinal(key)
        val env = encodeEnvelope(alias, biometricOnly, authed.iv, sealed)
        return StagedKey(key) {
            file.parentFile?.mkdirs()
            file.writeBytes(env)
        }
    }

    suspend fun unwrap(): ByteArray {
        val raw = file.readBytes()
        var off = 4
        val aliasLen = ((raw[off].toUByte().toInt()) shl 8) or raw[off + 1].toUByte().toInt()
        off += 2
        val alias = raw.copyOfRange(off, off + aliasLen).toString(Charsets.UTF_8)
        off += aliasLen
        val biometricOnly = (raw[off].toUByte().toInt() and 1) != 0
        off += 1
        val ivLen = raw[off].toUByte().toInt()
        off += 1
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
        runCatching { file.delete() }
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
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
    }
}

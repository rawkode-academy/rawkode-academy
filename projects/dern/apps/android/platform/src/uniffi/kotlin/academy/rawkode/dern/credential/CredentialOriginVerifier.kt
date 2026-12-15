package academy.rawkode.dern.credential

import android.net.Uri
import android.os.Build
import android.util.Base64
import androidx.annotation.RequiresApi
import androidx.credentials.provider.CallingAppInfo
import academy.rawkode.dern.autofill.fillTarget
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.CallerInfo
import academy.rawkode.dern.core.PasskeyAssertionResult
import academy.rawkode.dern.core.PasskeyCreatedResult
import academy.rawkode.dern.core.passkeyAssertionClientData
import academy.rawkode.dern.core.privilegedBrowserAllowlistJson
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

internal data class ParsedCreationOptions(
    val rpId: String,
    val rpName: String?,
    val userHandleB64: String,
    val userName: String,
    val userDisplayName: String?,
    val challengeB64: String,
    val pubKeyCredParams: List<Long>,
    val excludeCredentialsB64: List<String>,
    val userVerification: String,
)

internal data class ParsedCreateCandidate(
    val rpId: String?,
    val rpName: String?,
    val userName: String?,
)

internal data class ParsedAssertionOptions(
    val rpId: String,
    val challengeB64: String,
    val allowCredentialsB64: List<String>,
    val userVerification: String,
)

internal data class PasswordCallerTarget(
    val webDomain: String?,
    val webScheme: String?,
    val packageName: String?,
    val certSha256s: List<String>,
    val untrustedOriginSpoof: Boolean = false,
) {
    val displayLabel: String
        get() = when {
            !webDomain.isNullOrBlank() -> "${webScheme ?: "https"}://$webDomain"
            !packageName.isNullOrBlank() -> packageName
            else -> "Unknown caller"
        }
}

internal object WebAuthnJson {
    private const val ZERO_CHALLENGE_B64 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

    private fun normalizeBase64Url(raw: String): String =
        raw.trim().replace('+', '-').replace('/', '_').trimEnd('=')

    private fun extractHost(origin: String?): String? =
        origin?.trim()?.takeIf { it.isNotEmpty() }?.let { raw ->
            runCatching { java.net.URI(raw).host }.getOrNull()?.takeIf { it.isNotBlank() }
                ?: runCatching { Uri.parse(raw).host }.getOrNull()?.takeIf { it.isNotBlank() }
        }

    private fun JSONObject.optNonEmptyString(key: String): String? {
        if (isNull(key)) return null
        return optString(key, "").trim().takeIf { it.isNotEmpty() }
    }

    fun parseCreateCandidate(requestJson: String, originFallback: String? = null): ParsedCreateCandidate? {
        if (requestJson.isBlank()) return null
        val root = runCatching { JSONObject(requestJson) }.getOrNull() ?: return null
        val rp = root.optJSONObject("rp")
        val fallbackHost = extractHost(originFallback)
        val rpId = rp?.optNonEmptyString("id")
            ?: root.optNonEmptyString("rpId")
            ?: fallbackHost
        val rpName = rp?.optNonEmptyString("name")
        val user = root.optJSONObject("user")
        val userName = user?.optNonEmptyString("name")
            ?: user?.optNonEmptyString("displayName")
        return ParsedCreateCandidate(
            rpId = rpId,
            rpName = rpName,
            userName = userName,
        )
    }

    fun parseCreate(
        requestJson: String,
        originFallback: String? = null,
        hasClientDataHash: Boolean = false,
    ): ParsedCreationOptions {
        val root = JSONObject(requestJson)
        val rp = root.optJSONObject("rp")
        val fallbackHost = extractHost(originFallback)
        val rpId = rp?.optNonEmptyString("id")
            ?: root.optNonEmptyString("rpId")
            ?: fallbackHost
            ?: throw IllegalArgumentException("Missing WebAuthn rp.id")
        val rpName = rp?.optNonEmptyString("name")

        val user = root.optJSONObject("user")
            ?: throw IllegalArgumentException("Missing WebAuthn user object")
        val userHandleB64 = normalizeBase64Url(user.optNonEmptyString("id").orEmpty())
        if (userHandleB64.isEmpty()) throw IllegalArgumentException("Missing WebAuthn user.id")
        val userDisplayName = user.optNonEmptyString("displayName")
        val userName = user.optNonEmptyString("name")
            ?: userDisplayName
            ?: throw IllegalArgumentException("Missing WebAuthn user.name")

        val rawChallengeB64 = normalizeBase64Url(root.optNonEmptyString("challenge").orEmpty())
        val challengeB64 = if (rawChallengeB64.isEmpty()) {
            if (hasClientDataHash) {
                ZERO_CHALLENGE_B64
            } else {
                throw IllegalArgumentException("Missing WebAuthn challenge")
            }
        } else {
            rawChallengeB64
        }

        val paramsArr = root.optJSONArray("pubKeyCredParams")
        val algs = mutableListOf<Long>()
        if (paramsArr != null) {
            for (i in 0 until paramsArr.length()) {
                val obj = paramsArr.optJSONObject(i) ?: continue
                if (obj.optString("type", "public-key") == "public-key" && obj.has("alg")) {
                    algs += obj.getLong("alg")
                }
            }
        }

        val excludeArr = root.optJSONArray("excludeCredentials")
        val excludeIds = mutableListOf<String>()
        if (excludeArr != null) {
            for (i in 0 until excludeArr.length()) {
                val obj = excludeArr.optJSONObject(i) ?: continue
                val id = obj.optNonEmptyString("id")?.let(::normalizeBase64Url)?.takeIf { it.isNotEmpty() }
                if (id != null) excludeIds += id
            }
        }

        val authSel = root.optJSONObject("authenticatorSelection")
        val uv = authSel?.optNonEmptyString("userVerification")?.lowercase()
            ?.takeIf { it in setOf("required", "preferred", "discouraged") }
            ?: "preferred"

        return ParsedCreationOptions(
            rpId = rpId,
            rpName = rpName,
            userHandleB64 = userHandleB64,
            userName = userName,
            userDisplayName = userDisplayName,
            challengeB64 = challengeB64,
            pubKeyCredParams = algs,
            excludeCredentialsB64 = excludeIds,
            userVerification = uv,
        )
    }

    fun parseGet(requestJson: String, originFallback: String? = null): ParsedAssertionOptions {
        val root = JSONObject(requestJson)
        val fallbackHost = extractHost(originFallback)
        val rpId = root.optNonEmptyString("rpId")
            ?: fallbackHost
            ?: throw IllegalArgumentException("Missing WebAuthn rpId")
        val challengeB64 = normalizeBase64Url(root.optNonEmptyString("challenge").orEmpty())

        val allowArr = root.optJSONArray("allowCredentials")
        val allowIds = mutableListOf<String>()
        if (allowArr != null) {
            for (i in 0 until allowArr.length()) {
                val obj = allowArr.optJSONObject(i) ?: continue
                val id = obj.optNonEmptyString("id")?.let(::normalizeBase64Url)?.takeIf { it.isNotEmpty() }
                if (id != null) allowIds += id
            }
        }

        val uv = root.optNonEmptyString("userVerification")?.lowercase()
            ?.takeIf { it in setOf("required", "preferred", "discouraged") }
            ?: "preferred"

        return ParsedAssertionOptions(
            rpId = rpId,
            challengeB64 = challengeB64,
            allowCredentialsB64 = allowIds,
            userVerification = uv,
        )
    }

    fun registrationResponseJson(created: PasskeyCreatedResult): String {
        val transports = JSONArray().apply { created.transports.forEach { put(it) } }
        val response = JSONObject()
            .put("clientDataJSON", created.clientDataJsonB64.ifEmpty { "e30" })
            .put("attestationObject", created.attestationObjectB64)
            .put("authenticatorData", created.authenticatorDataB64)
            .put("publicKey", created.publicKeySpkiB64)
            .put("publicKeyAlgorithm", created.algorithm)
            .put("transports", transports)
        return JSONObject()
            .put("id", created.credentialIdB64)
            .put("rawId", created.credentialIdB64)
            .put("type", "public-key")
            .put("authenticatorAttachment", created.authenticatorAttachment)
            .put("clientExtensionResults", JSONObject())
            .put("response", response)
            .toString()
    }

    /**
     * The assertion response. [clientDataJsonB64] is the client data the
     * provider had Rust build for a caller that sent no hash; a caller that
     * sent one holds its own JSON.
     */
    fun assertionResponseJson(assertion: PasskeyAssertionResult, clientDataJsonB64: String? = null): String {
        val clientDataB64 = (clientDataJsonB64 ?: assertion.clientDataJsonB64).ifEmpty {
            Base64.encodeToString("{}".toByteArray(), Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
        }
        val response = JSONObject()
            .put("clientDataJSON", clientDataB64)
            .put("authenticatorData", assertion.authenticatorDataB64)
            .put("signature", assertion.signatureB64)
        if (assertion.userHandleB64.isNotEmpty()) {
            response.put("userHandle", assertion.userHandleB64)
        }
        return JSONObject()
            .put("id", assertion.credentialIdB64)
            .put("rawId", assertion.credentialIdB64)
            .put("type", "public-key")
            .put("authenticatorAttachment", assertion.authenticatorAttachment)
            .put("clientExtensionResults", JSONObject())
            .put("response", response)
            .toString()
    }
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
internal object CredentialOriginVerifier {
    /**
     * The origin a caller stated, as AndroidX reads it with Rust's
     * privileged-browser list; `null` when it stated none or the list
     * refused it. Rust checks it again when it derives the origin.
     */
    fun statedOrigin(callingAppInfo: CallingAppInfo?): String? {
        if (callingAppInfo == null || !callingAppInfo.isOriginPopulated()) return null
        return runCatching { callingAppInfo.getOrigin(privilegedBrowserAllowlistJson()) }
            .getOrNull()
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
    }

    /** The caller of a passkey request, for Rust to derive the origin from. */
    fun passkeyCaller(callingAppInfo: CallingAppInfo?): PasskeyCaller {
        if (callingAppInfo == null) return PasskeyCaller.Refused("Missing calling application identity")
        return PasskeyCaller.of(
            packageName = callingAppInfo.packageName,
            certSha256s = extractSigningCertSha256s(callingAppInfo),
            multipleSigners = callingAppInfo.signingInfoCompat.hasMultipleSigners,
            originPopulated = callingAppInfo.isOriginPopulated(),
            statedOrigin = statedOrigin(callingAppInfo),
        )
    }

    fun inspectPasswordCaller(callingAppInfo: CallingAppInfo?): PasswordCallerTarget {
        if (callingAppInfo == null) {
            return PasswordCallerTarget(null, null, null, emptyList())
        }
        val certs = extractSigningCertSha256s(callingAppInfo)
        if (callingAppInfo.isOriginPopulated()) {
            val origin = statedOrigin(callingAppInfo)
                ?: return PasswordCallerTarget(
                    webDomain = null,
                    webScheme = null,
                    packageName = callingAppInfo.packageName,
                    certSha256s = certs,
                    untrustedOriginSpoof = true,
                )
            val parsed = runCatching { Uri.parse(origin) }.getOrNull()
            val scheme = parsed?.scheme?.lowercase()
            val host = parsed?.host?.lowercase()
            val port = parsed?.port ?: -1
            val domainWithPort = if (!host.isNullOrBlank() && port > 0) "$host:$port" else host
            return PasswordCallerTarget(
                webDomain = domainWithPort,
                webScheme = scheme,
                packageName = callingAppInfo.packageName,
                certSha256s = certs,
            )
        }
        return PasswordCallerTarget(
            webDomain = null,
            webScheme = null,
            packageName = callingAppInfo.packageName,
            certSha256s = certs,
        )
    }

    fun extractSigningCertSha256s(callingAppInfo: CallingAppInfo): List<String> {
        val compat = callingAppInfo.signingInfoCompat
        val signatures = if (compat.hasMultipleSigners) {
            compat.apkContentsSigners
        } else {
            (compat.apkContentsSigners + compat.signingCertificateHistory).distinctBy {
                it.toByteArray().contentHashCode()
            }
        }
        if (signatures.isEmpty()) return emptyList()
        val md = MessageDigest.getInstance("SHA-256")
        return signatures.map { sig ->
            md.digest(sig.toByteArray()).joinToString("") { "%02x".format(it) }
        }.distinct()
    }
}

/** Rust's description of the caller, or `null` for one refused already. */
internal fun PasskeyCaller.callerInfo(): CallerInfo? = when (this) {
    is PasskeyCaller.App -> CallerInfo.AndroidApp(packageName, certSha256s, multipleSigners)
    is PasskeyCaller.Browser -> CallerInfo.AndroidBrowser(packageName, certSha256s, statedOrigin, Build.TYPE)
    is PasskeyCaller.Refused -> null
}

/** The target of a password request, for Rust to bind the release to. */
internal fun PasswordCallerTarget.autofillTarget(): AutofillTarget =
    fillTarget(webDomain, webScheme, packageName, certSha256s)

/**
 * Asks Rust whether [caller] may act for [rpId] and builds the client data
 * of an assertion over [challengeB64] with the origin Rust derived. The
 * ceremony derives the origin again; this only refuses a caller before
 * the sheet asks the user anything, and gives a caller that sent no client
 * data hash the JSON to return. Throws when Rust refuses the caller.
 */
internal suspend fun callerClientData(rpId: String, challengeB64: String, caller: CallerInfo): CallerClientData {
    val data = passkeyAssertionClientData(rpId, challengeB64, caller)
    val json = String(base64UrlDecode(data.clientDataJsonB64), Charsets.UTF_8)
    val origin = JSONObject(json).getString("origin")
    return CallerClientData(origin, data.clientDataJsonB64, base64UrlDecode(data.clientDataHashB64))
}

/** The client data Rust built for a caller, and the origin it holds. */
internal class CallerClientData(
    val origin: String,
    val clientDataJsonB64: String,
    val clientDataHash: ByteArray,
)

internal fun base64UrlDecode(value: String): ByteArray =
    Base64.decode(value, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)

internal fun base64UrlEncode(value: ByteArray): String =
    Base64.encodeToString(value, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)

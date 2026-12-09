package academy.rawkode.dern.autofill

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

/**
 * Browsers whose reported `webDomain` and `webScheme` Dern trusts, verified by
 * BOTH package name AND active APK signing certificate SHA-256 via
 * [PackageManager]. Any package not matching an entry here is treated as an
 * ordinary native app (`androidapp://<package>`) even if it populates `webDomain`.
 */
object TrustedBrowsers {
    private val ALLOWLIST: Map<String, Set<String>> = mapOf(
        // Google Chrome (Stable, Beta, Dev)
        "com.android.chrome" to setOf(
            "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83",
        ),
        "com.chrome.beta" to setOf(
            "da633d34b69e63ae2103b49d53ce052fc5f7f3c53aab94fdc2a208bdfd14249c",
        ),
        "com.chrome.dev" to setOf(
            "9044ee5fee4bbc5e21dd44665431c4eb1f1f71a32716a0bc927bcbb39233cabf",
        ),
        // Brave Browser
        "com.brave.browser" to setOf(
            "9c2db70513515fdbfbbc585b3edf3d7123d4dc67c94ffd306361c1d79bbf18ac",
        ),
        // Microsoft Edge (active key + earlier rotated v3 key)
        "com.microsoft.emmx" to setOf(
            "f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28",
            "01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9",
        ),
        // Samsung Internet
        "com.sec.android.app.sbrowser" to setOf(
            "34df0e7a9f1cf1892e45c056b4973cd81ccf148a4050d11aea4ac5a65f900a42",
        ),
        // Mozilla Firefox & Firefox Focus
        "org.mozilla.firefox" to setOf(
            "a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04",
        ),
        "org.mozilla.focus" to setOf(
            "6203a473be36d64ee37f87fa500edbc79eab930610ab9b9fa4ca7d5c1f1b4ffc",
        ),
        // Vivaldi Browser
        "com.vivaldi.browser" to setOf(
            "e8a78544655ba8c09817f732768f5689b1662ec4b2bc5a0bc0ec138d33ca3d1e",
        ),
        // DuckDuckGo Browser
        "com.duckduckgo.mobile.android" to setOf(
            "bb7bb31c573c46a1da7fc5c528a6acf432108456feec50810c7f33694eb3d2d4",
        ),
        // Opera Browser
        "com.opera.browser" to setOf(
            "5d6afbf87f652af04647ada0df634cf22370900b164b09d50bd23aa2cb5285b8",
        ),
        // Cromite
        "org.cromite.cromite" to setOf(
            "633fa41d8211d6d0916a819b89668c6de92e64232da67f9d16fd81c3b7e923ff",
        ),
    )

    /**
     * Returns `true` only if [packageName] is in [ALLOWLIST] and its current
     * active APK signing certificate matches an allowlisted SHA-256 digest.
     */
    fun isTrustedBrowser(context: Context, packageName: String?): Boolean {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return false
        val allowedCerts = ALLOWLIST[pkg] ?: return false
        val activeCerts = apkCertSha256s(context, pkg, singleSignerOnly = true)
        return activeCerts.size == 1 && activeCerts[0] in allowedCerts
    }

    /**
     * Returns the lowercase 64-hex SHA-256 certificate digest(s) for the
     * active APK signers of [packageName], or an empty list if unavailable.
     */
    fun apkCertSha256s(
        context: Context,
        packageName: String?,
        singleSignerOnly: Boolean = false,
    ): List<String> {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return emptyList()
        val info = runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                context.packageManager.getPackageInfo(
                    pkg,
                    PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()),
                )
            } else {
                @Suppress("DEPRECATION")
                context.packageManager.getPackageInfo(pkg, PackageManager.GET_SIGNING_CERTIFICATES)
            }
        }.getOrNull() ?: return emptyList()

        val signingInfo = info.signingInfo ?: return emptyList()
        if (singleSignerOnly && signingInfo.hasMultipleSigners()) return emptyList()
        val signers = signingInfo.apkContentsSigners ?: return emptyList()
        if (signers.isEmpty()) return emptyList()
        if (singleSignerOnly && signers.size != 1) return emptyList()

        val digest = MessageDigest.getInstance("SHA-256")
        return signers.map { sig ->
            digest.digest(sig.toByteArray()).joinToString("") { "%02x".format(it) }
        }
    }

    /**
     * Formats [ALLOWLIST] in the JSON schema expected by AndroidX
     * `CallingAppInfo.getOrigin(privilegedAllowlist)` (`apps[].info.signatures[].cert_fingerprint_sha256`
     * in uppercase colon-separated SHA-256 hex).
     */
    fun privilegedAllowlistJson(): String {
        val apps = JSONArray()
        ALLOWLIST.forEach { (pkg, certs) ->
            val signatures = JSONArray()
            certs.forEach { hex ->
                val colonHex = hex.chunked(2).joinToString(":") { it.uppercase() }
                signatures.put(
                    JSONObject()
                        .put("build", "release")
                        .put("cert_fingerprint_sha256", colonHex),
                )
            }
            val info = JSONObject()
                .put("package_name", pkg)
                .put("signatures", signatures)
            apps.put(
                JSONObject()
                    .put("type", "android")
                    .put("info", info),
            )
        }
        return JSONObject().put("apps", apps).toString()
    }
}

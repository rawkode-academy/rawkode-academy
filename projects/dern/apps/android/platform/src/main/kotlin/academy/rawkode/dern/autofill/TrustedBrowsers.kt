package academy.rawkode.dern.autofill

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import java.security.MessageDigest

/**
 * Browsers whose reported `webDomain` and `webScheme` Dern trusts, verified by
 * BOTH package name AND active APK signing certificate SHA-256 via
 * [PackageManager]. Any package not matching an entry here is treated as an
 * ordinary native app (`androidapp://<package>`) even if it populates `webDomain`.
 */
object TrustedBrowsers {
    private data class TrustedSignature(
        val sha256: String,
        val build: String = "release",
    )

    private data class AllowlistEntry(
        val signatures: List<TrustedSignature>,
        val autofillBrowser: Boolean = true,
    )

    private val ALLOWLIST: Map<String, AllowlistEntry> = mapOf(
        // Google Chrome (Stable, Beta, Dev, Canary) & Chromium
        "com.android.chrome" to AllowlistEntry(
            listOf(
                TrustedSignature("f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83", "release"),
                TrustedSignature("1975b2f17177bc89a5dff31f9e64a6cae281a53dc1d1d59b1d147fe1c82afa00", "userdebug"),
            ),
        ),
        "com.chrome.beta" to AllowlistEntry(
            listOf(
                TrustedSignature("da633d34b69e63ae2103b49d53ce052fc5f7f3c53aab94fdc2a208bdfd14249c", "release"),
                TrustedSignature("3d7a1223019aa39d9ea0e3436ab7c0896bfb4fb679f4de5fe7c23f326c8f994a", "release"),
            ),
        ),
        "com.chrome.dev" to AllowlistEntry(
            listOf(
                TrustedSignature("9044ee5fee4bbc5e21dd44665431c4eb1f1f71a32716a0bc927bcbb39233cabf", "release"),
                TrustedSignature("3d7a1223019aa39d9ea0e3436ab7c0896bfb4fb679f4de5fe7c23f326c8f994a", "release"),
            ),
        ),
        "com.chrome.canary" to AllowlistEntry(
            listOf(
                TrustedSignature("2019dfa1fb23efbf70c5bcd1443c5beab04f3f2ff4366e9ac1e3457639a24cfc", "release"),
            ),
        ),
        "org.chromium.chrome" to AllowlistEntry(
            listOf(
                TrustedSignature("c6adb8b83c6d4c17d292afde56fd488a51d316ff8f2c11c5410223bff8a7dbb3", "release"),
                TrustedSignature("1975b2f17177bc89a5dff31f9e64a6cae281a53dc1d1d59b1d147fe1c82afa00", "userdebug"),
            ),
        ),
        // Google Play Services (Credential Manager / WebAuthn proxy for Chrome & Android browsers)
        "com.google.android.gms" to AllowlistEntry(
            listOf(
                TrustedSignature("7ce83c1b71f3d572fed04c8d40c5cb10ff75e6d87d9df6fbd53f0468c2905053", "release"),
                TrustedSignature("d22cc500299fb22873a01a010de1c82fbe4d061119b94814dd301dab50cb7678", "release"),
                TrustedSignature("f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83", "release"),
                TrustedSignature("1975b2f17177bc89a5dff31f9e64a6cae281a53dc1d1d59b1d147fe1c82afa00", "userdebug"),
            ),
            autofillBrowser = false,
        ),
        // Brave Browser (Stable, Beta, Nightly)
        "com.brave.browser" to AllowlistEntry(
            listOf(TrustedSignature("9c2db70513515fdbfbbc585b3edf3d7123d4dc67c94ffd306361c1d79bbf18ac", "release")),
        ),
        "com.brave.browser_beta" to AllowlistEntry(
            listOf(TrustedSignature("9c2db70513515fdbfbbc585b3edf3d7123d4dc67c94ffd306361c1d79bbf18ac", "release")),
        ),
        "com.brave.browser_nightly" to AllowlistEntry(
            listOf(TrustedSignature("9c2db70513515fdbfbbc585b3edf3d7123d4dc67c94ffd306361c1d79bbf18ac", "release")),
        ),
        // Microsoft Edge (Stable, Beta, Dev, Canary; active + earlier rotated key)
        "com.microsoft.emmx" to AllowlistEntry(
            listOf(
                TrustedSignature("f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28", "release"),
                TrustedSignature("01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9", "release"),
            ),
        ),
        "com.microsoft.emmx.beta" to AllowlistEntry(
            listOf(
                TrustedSignature("f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28", "release"),
                TrustedSignature("01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9", "release"),
            ),
        ),
        "com.microsoft.emmx.dev" to AllowlistEntry(
            listOf(
                TrustedSignature("f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28", "release"),
                TrustedSignature("01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9", "release"),
            ),
        ),
        "com.microsoft.emmx.canary" to AllowlistEntry(
            listOf(
                TrustedSignature("f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28", "release"),
                TrustedSignature("01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9", "release"),
            ),
        ),
        // Samsung Internet (Stable, Beta)
        "com.sec.android.app.sbrowser" to AllowlistEntry(
            listOf(TrustedSignature("34df0e7a9f1cf1892e45c056b4973cd81ccf148a4050d11aea4ac5a65f900a42", "release")),
        ),
        "com.sec.android.app.sbrowser.beta" to AllowlistEntry(
            listOf(TrustedSignature("34df0e7a9f1cf1892e45c056b4973cd81ccf148a4050d11aea4ac5a65f900a42", "release")),
        ),
        // Mozilla Firefox (Stable, Beta, Fenix Nightly, Focus)
        "org.mozilla.firefox" to AllowlistEntry(
            listOf(TrustedSignature("a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04", "release")),
        ),
        "org.mozilla.firefox_beta" to AllowlistEntry(
            listOf(TrustedSignature("a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04", "release")),
        ),
        "org.mozilla.fenix" to AllowlistEntry(
            listOf(TrustedSignature("5004779088e7f988d5bc5cc5f8798febf4f8cd084a1b2a46efd4c8ee4aeaf211", "release")),
        ),
        "org.mozilla.focus" to AllowlistEntry(
            listOf(TrustedSignature("6203a473be36d64ee37f87fa500edbc79eab930610ab9b9fa4ca7d5c1f1b4ffc", "release")),
        ),
        // Vivaldi Browser (Stable, Snapshot)
        "com.vivaldi.browser" to AllowlistEntry(
            listOf(TrustedSignature("e8a78544655ba8c09817f732768f5689b1662ec4b2bc5a0bc0ec138d33ca3d1e", "release")),
        ),
        "com.vivaldi.browser.snapshot" to AllowlistEntry(
            listOf(TrustedSignature("e8a78544655ba8c09817f732768f5689b1662ec4b2bc5a0bc0ec138d33ca3d1e", "release")),
        ),
        // DuckDuckGo Browser
        "com.duckduckgo.mobile.android" to AllowlistEntry(
            listOf(TrustedSignature("bb7bb31c573c46a1da7fc5c528a6acf432108456feec50810c7f33694eb3d2d4", "release")),
        ),
        // Opera Browser (Stable, Beta, Mini)
        "com.opera.browser" to AllowlistEntry(
            listOf(TrustedSignature("5d6afbf87f652af04647ada0df634cf22370900b164b09d50bd23aa2cb5285b8", "release")),
        ),
        "com.opera.browser.beta" to AllowlistEntry(
            listOf(TrustedSignature("5d6afbf87f652af04647ada0df634cf22370900b164b09d50bd23aa2cb5285b8", "release")),
        ),
        "com.opera.mini.native" to AllowlistEntry(
            listOf(TrustedSignature("57acbc525f1b2ebd19196cd6f014397cc910fd18841e0ae850febc3e1e593ff2", "release")),
        ),
        // Vanadium (GrapheneOS)
        "app.vanadium.browser" to AllowlistEntry(
            listOf(TrustedSignature("c6adb8b83c6d4c17d292afde56fd488a51d316ff8f2c11c5410223bff8a7dbb3", "release")),
        ),
        // Cromite
        "org.cromite.cromite" to AllowlistEntry(
            listOf(TrustedSignature("633fa41d8211d6d0916a819b89668c6de92e64232da67f9d16fd81c3b7e923ff", "release")),
        ),
    )

    /**
     * Returns `true` only if [packageName] is an autofill-trusted browser in
     * [ALLOWLIST] and its current active APK signing certificate matches an
     * allowlisted SHA-256 digest permitted on this OS build type.
     */
    fun isTrustedBrowser(context: Context, packageName: String?): Boolean {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return false
        val entry = ALLOWLIST[pkg]?.takeIf { it.autofillBrowser } ?: return false
        val allowedCerts = entry.signatures
            .filter { it.build == "release" || (it.build == "userdebug" && Build.TYPE == "userdebug") }
            .map { it.sha256 }
            .toSet()
        if (allowedCerts.isEmpty()) return false
        val activeCerts = apkCertSha256s(context, pkg, singleSignerOnly = true)
        return activeCerts.size == 1 && activeCerts[0] in allowedCerts
    }

    /** Whether [packageName] is in the built-in table, whatever certificate it is signed with. */
    fun isBuiltIn(packageName: String): Boolean = packageName in ALLOWLIST

    /**
     * Whether [packageName] opens any website: it answers a web link that
     * names no host, which an app that only opens its own links does not.
     * Rust never lets a login be always allowed for one ([ALLOWLIST] or not),
     * since that would pass the login to every site it shows.
     */
    fun opensAnyWebsite(context: Context, packageName: String?): Boolean {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return false
        return pkg in websiteOpeners(context, pkg)
    }

    /** The installed apps that open any website, as [opensAnyWebsite] tells them. */
    fun installedBrowsers(context: Context): Set<String> = websiteOpeners(context, null)

    private fun websiteOpeners(context: Context, packageName: String?): Set<String> {
        val link = Intent(Intent.ACTION_VIEW, Uri.fromParts("https", "", null))
            .addCategory(Intent.CATEGORY_BROWSABLE)
            .setPackage(packageName)
        val handlers = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.packageManager.queryIntentActivities(
                link,
                PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_ALL.toLong()),
            )
        } else {
            @Suppress("DEPRECATION")
            context.packageManager.queryIntentActivities(link, PackageManager.MATCH_ALL)
        }
        return handlers.mapNotNullTo(mutableSetOf()) { it.activityInfo?.packageName }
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
}

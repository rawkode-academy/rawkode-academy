package academy.rawkode.dern.autofill

import android.os.Build
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.autofillMatches
import kotlinx.coroutines.CancellationException

// Secret release from the autofill, process-text and credential sheets goes
// through Rust (WP-C5, S13): the sheets describe the caller as Android
// reported it and Rust decides, from the package and certificate digests,
// whether a browser may name a page, whether the item fits, and whether a
// confirmation the user gave lets it go anyway (and records that). No class
// in these packages reads an item or a TOTP secret itself;
// scripts/android-secret-release.test.mjs checks that.

/**
 * The caller of a fill as Android reported it, for Rust to bind the release
 * to. [webDomain] and [webScheme] are what the view structure or request
 * named, whatever Kotlin thinks of the browser: Rust uses them only when
 * [packageName] and [certSha256s] are a browser on its trusted list.
 */
fun fillTarget(
    webDomain: String?,
    webScheme: String?,
    packageName: String?,
    certSha256s: List<String>,
): AutofillTarget = AutofillTarget(
    webDomain = webDomain?.trim()?.takeIf { it.isNotEmpty() },
    webScheme = webScheme?.trim()?.lowercase()?.takeIf { it.isNotEmpty() },
    appPackage = packageName?.trim()?.takeIf { it.isNotEmpty() },
    appCertSha256s = certSha256s,
    androidBuildType = Build.TYPE,
    serviceIdentifiers = emptyList(),
)

/**
 * Whether the item [vault]/[name] is saved for the page or app in front of
 * the user, by the login chooser's rules and from its non-secret summary.
 * Only a hint for the sheet, which then asks before a secret goes to
 * another site; Rust makes the release decision itself.
 */
suspend fun fitsFillTarget(
    client: DernClient,
    vault: String,
    name: String,
    webDomain: String?,
    webScheme: String?,
    packageName: String?,
    certSha256s: List<String>,
): Boolean {
    val entry = try {
        LoginIndex.get(client).firstOrNull { it.vault == vault && it.name == name }
            ?: LoginIndex.totps(client).firstOrNull { it.vault == vault && it.name == name }?.toLoginEntry()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    } ?: return false
    return autofillMatches(listOf(entry), webDomain, webScheme, packageName, certSha256s).isNotEmpty()
}

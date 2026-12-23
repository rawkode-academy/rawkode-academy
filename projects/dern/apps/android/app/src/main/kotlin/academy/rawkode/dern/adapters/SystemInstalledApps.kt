package academy.rawkode.dern.adapters

import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.data.InstalledApp
import academy.rawkode.dern.data.InstalledApps
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager

/**
 * [InstalledApps] from Android's package manager. It sees the apps the
 * manifest's `<queries>` name: launcher apps and those that open websites.
 */
class SystemInstalledApps(private val application: Context) : InstalledApps {
    private val packages: PackageManager
        get() = application.packageManager

    override fun candidates(): List<InstalledApp> {
        val browsers = TrustedBrowsers.installedBrowsers(application)
        val launcher = packages.queryIntentActivities(
            Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER),
            0,
        ).mapNotNull { it.activityInfo?.packageName }
        return (browsers + launcher)
            .filterNot { it == application.packageName || TrustedBrowsers.isBuiltIn(it) }
            .mapNotNull { packageName ->
                label(packageName)?.let { InstalledApp(packageName, it, browser = packageName in browsers) }
            }
            .sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER, InstalledApp::label))
    }

    override fun label(packageName: String): String? = try {
        packages.getApplicationInfo(packageName, 0).loadLabel(packages).toString().ifBlank { packageName }
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    override fun certSha256s(packageName: String): List<String> =
        TrustedBrowsers.apkCertSha256s(application, packageName)
}

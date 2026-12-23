package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.InstalledApp
import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.content.pm.Signature
import android.content.pm.SigningInfo
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadow.api.Shadow
import java.security.MessageDigest

/** The apps the trusted browsers setting offers, as Android reports them. */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class SystemInstalledAppsTest {
    private val application: Application = ApplicationProvider.getApplicationContext()
    private val apps = SystemInstalledApps(application)

    private fun install(packageName: String, label: String, browser: Boolean) {
        val signer = Shadow.newInstanceOf(SigningInfo::class.java)
        shadowOf(signer).setSignatures(arrayOf(Signature("0a0b")))
        val packages = shadowOf(application.packageManager)
        packages.installPackage(
            PackageInfo().apply {
                this.packageName = packageName
                signingInfo = signer
                applicationInfo = ApplicationInfo().apply {
                    this.packageName = packageName
                    nonLocalizedLabel = label
                }
            },
        )
        val activity = ComponentName(packageName, "$packageName.Main")
        packages.addActivityIfNotPresent(activity)
        val filter = if (browser) {
            IntentFilter(Intent.ACTION_VIEW).apply {
                addCategory(Intent.CATEGORY_DEFAULT)
                addCategory(Intent.CATEGORY_BROWSABLE)
                addDataScheme("https")
            }
        } else {
            IntentFilter(Intent.ACTION_MAIN).apply { addCategory(Intent.CATEGORY_LAUNCHER) }
        }
        packages.addIntentFilterForActivity(activity, filter)
    }

    @Test
    fun builtInBrowsersAndDernAreNotOffered() {
        install("com.example.notes", "notes", browser = false)
        install("com.example.browser", "Browser", browser = true)
        // Chrome's name with another certificate is still not offered.
        install("com.android.chrome", "Chrome", browser = true)
        install(application.packageName, "Dern", browser = false)

        assertEquals(
            listOf(
                InstalledApp("com.example.browser", "Browser", browser = true),
                InstalledApp("com.example.notes", "notes", browser = false),
            ),
            apps.candidates(),
        )
    }

    @Test
    fun theCertificateIsTheOneTheAppIsSignedWith() {
        install("com.example.browser", "Browser", browser = true)
        val digest = MessageDigest.getInstance("SHA-256").digest(byteArrayOf(0x0a, 0x0b))
            .joinToString("") { "%02x".format(it) }

        assertEquals(listOf(digest), apps.certSha256s("com.example.browser"))
        assertTrue(apps.certSha256s("com.example.missing").isEmpty())
        assertNull(apps.label("com.example.missing"))
    }
}

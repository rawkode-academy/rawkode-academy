package academy.rawkode.dern

import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.ui.DernApp

/**
 * The only activity: every screen is Compose. A [FragmentActivity] so that
 * it can show the fingerprint prompt.
 */
class MainActivity : FragmentActivity() {
    private val viewModel: DernViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Secrets are on screen: keep them out of screenshots, screen
        // recordings, recent apps, overlays, and other autofill services.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            window.setHideOverlayWindows(true)
        }
        window.decorView.filterTouchesWhenObscured = true
        window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS

        val app = application as DernApplication
        app.checkAutoLockDeadline()
        viewModel.syncLockState()

        viewModel.keys = KeystoreKey(this, keyringDir(this))
        enableEdgeToEdge()
        setContent { DernApp(viewModel) }
    }

    override fun onDestroy() {
        // Rotation makes a new activity; don't keep the old one alive.
        if ((viewModel.keys as? KeystoreKey)?.activity === this) viewModel.keys = null
        super.onDestroy()
    }

    override fun onStart() {
        val app = application as DernApplication
        app.checkAutoLockDeadline()
        viewModel.syncLockState()
        ClipboardHelper.clearIfExpired(this)
        super.onStart()
    }

    override fun onResume() {
        super.onResume()
        val app = application as DernApplication
        app.checkAutoLockDeadline()
        viewModel.syncLockState()
    }
}

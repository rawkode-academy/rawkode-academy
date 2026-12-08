package academy.rawkode.dern

import android.os.Bundle
import android.os.SystemClock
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
    private var stoppedAt: Long? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Secrets are on screen: keep them out of screenshots, screen
        // recordings and the recent apps preview.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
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
        super.onStart()
        val stopped = stoppedAt ?: return
        stoppedAt = null
        if (SystemClock.elapsedRealtime() - stopped > AUTO_LOCK_MS) viewModel.lock()
    }

    override fun onStop() {
        super.onStop()
        stoppedAt = SystemClock.elapsedRealtime()
    }

    private companion object {
        /** Lock after this long in the background. */
        const val AUTO_LOCK_MS = 5 * 60 * 1000L
    }
}

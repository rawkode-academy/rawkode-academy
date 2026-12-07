package academy.rawkode.dern

import android.os.Bundle
import android.os.SystemClock
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import academy.rawkode.dern.ui.DernApp

/** The only activity: every screen is Compose. */
class MainActivity : ComponentActivity() {
    private val viewModel: DernViewModel by viewModels()
    private var stoppedAt: Long? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Secrets are on screen: keep them out of screenshots, screen
        // recordings and the recent apps preview.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge()
        setContent { DernApp(viewModel) }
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

package academy.rawkode.dern.ui

import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import com.journeyapps.barcodescanner.CaptureActivity

/**
 * QR scanner activity hardened with [WindowManager.LayoutParams.FLAG_SECURE]
 * and overlay suppression so pairing tickets, `otpauth://` TOTP secrets, and
 * `DERN-A1-...` secret keys never appear in screenshots or screen recordings.
 */
class SecureCaptureActivity : CaptureActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            window.setHideOverlayWindows(true)
        }
        window.decorView.filterTouchesWhenObscured = true
    }
}

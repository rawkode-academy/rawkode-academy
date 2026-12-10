package academy.rawkode.dern

import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/**
 * Hosts the Flutter engine inside a [FlutterFragmentActivity] so Android
 * [androidx.biometric.BiometricPrompt] works seamlessly, while enforcing
 * screenshot/overlay/autofill-leakage protections.
 */
class MainActivity : FlutterFragmentActivity() {
    private var bridgePlugin: DernBridgePlugin? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setFlags(
            WindowManager.LayoutParams.FLAG_SECURE,
            WindowManager.LayoutParams.FLAG_SECURE,
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            window.setHideOverlayWindows(true)
        }
        window.decorView.filterTouchesWhenObscured = true
        window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val plugin = DernBridgePlugin(this)
        val channel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            DernBridgePlugin.CHANNEL_NAME,
        )
        plugin.attachChannel(channel)
        channel.setMethodCallHandler(plugin)
        bridgePlugin = plugin
    }

    override fun onStart() {
        super.onStart()
        (application as? DernApplication)?.checkAutoLockDeadline()
        DernClipboard.clearIfExpired(this)
    }

    override fun onResume() {
        super.onResume()
        (application as? DernApplication)?.checkAutoLockDeadline()
        DernClipboard.clearIfExpired(this)
    }

    override fun onDestroy() {
        OAuthKeepAliveService.forceStop(applicationContext)
        bridgePlugin?.dispose()
        bridgePlugin = null
        super.onDestroy()
    }
}

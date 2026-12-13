package academy.rawkode.sough

import androidx.lifecycle.lifecycleScope
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel

/**
 * Main Flutter host activity attaching Sough's MethodChannel, EventChannel,
 * and Media3 Android Auto session controller bridge.
 */
class MainActivity : FlutterFragmentActivity() {
    private var bridgePlugin: SoughBridgePlugin? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val plugin = SoughBridgePlugin(this)
        val channel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            SoughBridgePlugin.CHANNEL_NAME,
        )
        plugin.attachChannel(channel)
        channel.setMethodCallHandler(plugin)

        val playbackChannel = EventChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            SoughBridgePlugin.PLAYBACK_CHANNEL_NAME,
        )
        playbackChannel.setStreamHandler(plugin.mediaBridge)

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "sough/priority")
            .setMethodCallHandler(
                ArticlePriorityHandler(
                    { getSharedPreferences("article_priority", MODE_PRIVATE) },
                    lifecycleScope,
                ),
            )

        bridgePlugin = plugin
    }

    override fun onDestroy() {
        OAuthKeepAliveService.forceStop(applicationContext)
        bridgePlugin?.dispose()
        bridgePlugin = null
        super.onDestroy()
    }
}

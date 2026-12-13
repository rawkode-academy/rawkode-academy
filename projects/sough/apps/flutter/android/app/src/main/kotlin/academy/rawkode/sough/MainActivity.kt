package academy.rawkode.sough

import androidx.lifecycle.lifecycleScope
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.Scope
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

    private var notebookReply: MethodChannel.Result? = null
    private val notebookConsent = registerForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult(),
    ) { result ->
        val token = runCatching {
            Identity.getAuthorizationClient(this)
                .getAuthorizationResultFromIntent(result.data).accessToken
        }.getOrNull()
        finishNotebookAuth(token)
    }

    private fun finishNotebookAuth(token: String?) {
        notebookReply?.success(token)
        notebookReply = null
    }

    private fun authoriseNotebook(reply: MethodChannel.Result) {
        if (notebookReply != null) {
            reply.success(null)
            return
        }
        notebookReply = reply
        val request = AuthorizationRequest.builder()
            .setRequestedScopes(listOf(Scope("https://www.googleapis.com/auth/notebook")))
            .build()
        Identity.getAuthorizationClient(this).authorize(request)
            .addOnSuccessListener { result ->
                if (notebookReply !== reply) return@addOnSuccessListener
                val intent = result.pendingIntent
                if (intent == null) {
                    finishNotebookAuth(result.accessToken)
                } else {
                    runCatching {
                        notebookConsent.launch(IntentSenderRequest.Builder(intent).build())
                    }.onFailure { finishNotebookAuth(null) }
                }
            }
            .addOnFailureListener { finishNotebookAuth(null) }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "sough/notebook")
            .setMethodCallHandler { call, reply ->
                if (call.method == "authorise") authoriseNotebook(reply) else reply.notImplemented()
            }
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
        finishNotebookAuth(null)
        OAuthKeepAliveService.forceStop(applicationContext)
        bridgePlugin?.dispose()
        bridgePlugin = null
        super.onDestroy()
    }
}

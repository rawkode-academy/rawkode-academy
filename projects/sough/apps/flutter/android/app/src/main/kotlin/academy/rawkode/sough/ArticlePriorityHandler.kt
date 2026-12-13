package academy.rawkode.sough

import android.content.SharedPreferences
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.prompt.Candidate
import com.google.mlkit.genai.prompt.Generation
import com.google.mlkit.genai.prompt.TextPart
import com.google.mlkit.genai.prompt.generateContentRequest
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** Separate from the library dispatcher so preferences stay on this device. */
internal class ArticlePriorityHandler(
    preferencesProvider: () -> SharedPreferences,
    private val scope: CoroutineScope,
    private val generate: suspend (String) -> String? = ::askNano,
) : MethodChannel.MethodCallHandler {
    private val preferences by lazy(preferencesProvider)
    private val inference = Mutex()

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        scope.launch {
            val value = try {
                withContext(Dispatchers.IO) {
                    val text = call.arguments as? String
                    when (call.method) {
                        "load" -> preferences.getString("prompt", "")
                        "save" -> text != null && text.length <= 1200 &&
                            preferences.edit().putString("prompt", text).commit()
                        "rank" -> text?.takeIf { it.length in 1..6000 }?.let {
                            withTimeoutOrNull(20_000) { inference.withLock { generate(it) } }
                        }
                        else -> null
                    }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null
            } catch (_: LinkageError) {
                null
            }
            result.success(value)
        }
    }
}

private suspend fun askNano(input: String): String? {
    val model = Generation.getClient()
    try {
        if (model.checkStatus() != FeatureStatus.AVAILABLE) return null
        val request = generateContentRequest(TextPart(input)) {
            maxOutputTokens = 96
            temperature = 0.2f
        }
        return model.generateContent(request).candidates.singleOrNull()
            ?.takeIf { it.finishReason == Candidate.FinishReason.STOP }
            ?.text?.takeIf { it.length <= 256 }
    } finally {
        model.close()
    }
}

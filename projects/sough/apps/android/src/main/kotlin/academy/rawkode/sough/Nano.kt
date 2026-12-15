package academy.rawkode.sough

import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.prompt.Candidate
import com.google.mlkit.genai.prompt.Generation
import com.google.mlkit.genai.prompt.TextPart
import com.google.mlkit.genai.prompt.generateContentRequest

internal suspend fun askNano(input: String): String? {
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

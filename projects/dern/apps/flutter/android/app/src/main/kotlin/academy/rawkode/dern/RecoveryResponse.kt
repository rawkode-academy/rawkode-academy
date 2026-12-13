package academy.rawkode.dern

import java.util.Base64
import org.json.JSONArray
import org.json.JSONObject

/** Only fixed descriptions may leave the credential callback. Provider errors can contain JSON. */
internal class RecoveryFailure(val description: String) : Exception()

internal object RecoveryResponse {
    fun encode(value: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(value)

    fun bytes(json: JSONObject, key: String): ByteArray {
        val value = json.opt(key) as? String ?: throw RecoveryFailure("Missing $key in passkey response.")
        return decode(value, key)
    }

    private fun decode(value: String, key: String): ByteArray {
        val bytes = try {
            Base64.getUrlDecoder().decode(value)
        } catch (_: IllegalArgumentException) {
            throw RecoveryFailure("Invalid $key encoding in passkey response.")
        }
        if (bytes.isEmpty() || encode(bytes) != value.trimEnd('=')) {
            throw RecoveryFailure("Invalid $key in passkey response.")
        }
        return bytes
    }

    // Do not constrain transports. A synced passkey can have several transports.
    fun verificationRequest(
        domain: String, challenge: ByteArray, prfInput: ByteArray, target: ByteArray? = null
    ): JSONObject {
        val request = JSONObject()
            .put("rpId", domain).put("challenge", encode(challenge))
            .put("userVerification", "required").put("timeout", 90000)
            .put("extensions", JSONObject().put("prf", JSONObject().put(
                "eval", JSONObject().put("first", encode(prfInput))
            )))
        if (target != null) {
            request.put("allowCredentials", JSONArray().put(
                JSONObject().put("type", "public-key").put("id", encode(target))
            ))
        }
        return request
    }

    enum class Lookup { EXACT, BROWSE, CANCEL }

    // Only a missing credential or a well-formed but different ID allows another lookup.
    // Never retry malformed responses, cancellation, missing PRF or signature failures.
    suspend fun enrolledAssertion(
        expected: ByteArray,
        lookup: suspend (ByteArray?) -> JSONObject?,
        choose: suspend (mismatch: Boolean) -> Lookup
    ): JSONObject {
        var mode = Lookup.EXACT
        while (true) {
            val result = lookup(if (mode == Lookup.EXACT) expected else null)
            if (result != null && bytes(result, "rawId").contentEquals(expected)) return result
            mode = choose(result != null)
            if (mode == Lookup.CANCEL) throw RecoveryFailure("Verification stopped. The saved passkey was not enrolled.")
        }
    }

    fun checkRegistration(json: JSONObject) {
        // Missing extension output at creation is inconclusive. Always require PRF on assertion.
        val enabled = json.optJSONObject("clientExtensionResults")?.optJSONObject("prf")?.opt("enabled")
        if (enabled == false) {
            throw RecoveryFailure("The saved passkey reports PRF is disabled. Use a provider or security key with PRF support.")
        }
    }

    // Some providers pad rawId on only one of the two calls. Compare decoded IDs.
    fun credentialId(json: JSONObject, expected: ByteArray?): ByteArray {
        val id = bytes(json, "rawId")
        if (expected != null && !id.contentEquals(expected)) {
            throw RecoveryFailure("The provider returned a different passkey. Select the one just created.")
        }
        return id
    }

    fun prf(json: JSONObject): ByteArray {
        val first = json.optJSONObject("clientExtensionResults")?.optJSONObject("prf")
            ?.optJSONObject("results")?.opt("first")
            ?: throw RecoveryFailure(
                "The provider returned a passkey without a PRF result. Try an updated provider or a PRF-capable security key."
            )
        if (first !is String) throw RecoveryFailure("The provider returned an invalid PRF result.")
        val output = decode(first, "PRF result")
        if (output.size != 32) {
            output.fill(0)
            throw RecoveryFailure("The provider returned an invalid PRF result length.")
        }
        return output
    }
}

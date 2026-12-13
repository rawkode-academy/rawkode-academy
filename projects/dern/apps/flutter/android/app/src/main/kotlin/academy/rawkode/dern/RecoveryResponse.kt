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

    // Route the immediate assertion back to the authenticator that saved the passkey.
    // Transport hints never replace the credential ID or signature checks.
    fun descriptor(registration: JSONObject, id: ByteArray): JSONObject {
        val descriptor = JSONObject().put("type", "public-key").put("id", encode(id))
        val reported = registration.optJSONObject("response")?.optJSONArray("transports")
        if (registration.optString("authenticatorAttachment") == "platform") {
            descriptor.put("transports", JSONArray().put("internal"))
        } else if (reported != null && reported.length() > 0) {
            descriptor.put("transports", reported)
        }
        return descriptor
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

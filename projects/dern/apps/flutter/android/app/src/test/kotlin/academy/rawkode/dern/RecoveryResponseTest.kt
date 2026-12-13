package academy.rawkode.dern

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test

class RecoveryResponseTest {
    private fun assertion(first: Any) = JSONObject().put("clientExtensionResults",
        JSONObject().put("prf", JSONObject().put("results", JSONObject().put("first", first))))

    @Test fun verificationDiscoversResidentPasskeysAndStillRequiresPrfAndVerification() {
        val nonce = ByteArray(32) { it.toByte() }
        val input = ByteArray(32) { (it + 1).toByte() }
        val request = RecoveryResponse.verificationRequest("dern.rawkode.academy", nonce, input)
        assertFalse(request.has("allowCredentials"))
        assertEquals("dern.rawkode.academy", request.getString("rpId"))
        assertEquals(RecoveryResponse.encode(nonce), request.getString("challenge"))
        assertEquals("required", request.getString("userVerification"))
        val eval = request.getJSONObject("extensions").getJSONObject("prf").getJSONObject("eval")
        assertEquals(RecoveryResponse.encode(input), eval.getString("first"))
    }

    @Test fun explicitPrfRejectionIsDifferentFromAnUnknownRegistrationCapability() {
        RecoveryResponse.checkRegistration(JSONObject())
        RecoveryResponse.checkRegistration(JSONObject("""{"clientExtensionResults":{"prf":{"enabled":true}}}"""))
        assertThrows(RecoveryFailure::class.java) {
            RecoveryResponse.checkRegistration(JSONObject("""{"clientExtensionResults":{"prf":{"enabled":false}}}"""))
        }
    }

    @Test fun credentialIdsCompareByBytes() {
        val expected = byteArrayOf(-1)
        for (value in listOf("_w==", "_w")) {
            assertArrayEquals(expected, RecoveryResponse.credentialId(JSONObject().put("rawId", value), expected))
        }
        for (value in listOf("AA", "", "_x", "!")) {
            assertThrows(RecoveryFailure::class.java) {
                RecoveryResponse.credentialId(JSONObject().put("rawId", value), expected)
            }
        }
    }

    @Test fun onlyAcceptsCompletePrfResults() {
        val output = ByteArray(32) { it.toByte() }
        val first = RecoveryResponse.encode(output)
        assertArrayEquals(output, RecoveryResponse.prf(assertion(first)))
        for (value in listOf("sensitive!", "", first.dropLast(1), first + "AA", 42)) {
            val error = assertThrows(RecoveryFailure::class.java) { RecoveryResponse.prf(assertion(value)) }
            assertFalse(error.description.contains("sensitive"))
        }
    }

    @Test fun registrationSupportFlagCannotReplaceAnAssertionResult() {
        for (json in listOf(JSONObject(), JSONObject("""{"clientExtensionResults":{"prf":{"enabled":true}}}"""))) {
            assertThrows(RecoveryFailure::class.java) { RecoveryResponse.prf(json) }
        }
    }
}

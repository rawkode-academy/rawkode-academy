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

    @Test fun platformVerificationUsesTheSavedCredentialOnThisDevice() {
        val registration = JSONObject("""{"authenticatorAttachment":"platform","response":{"transports":["internal","hybrid"]}}""")
        val descriptor = RecoveryResponse.descriptor(registration, byteArrayOf(-1))
        assertEquals("_w", descriptor.getString("id"))
        assertEquals("public-key", descriptor.getString("type"))
        assertEquals("""["internal"]""", descriptor.getJSONArray("transports").toString())
    }

    @Test fun externalKeysKeepTheirTransportsAndUnknownKeysRemainUnrestricted() {
        val key = JSONObject("""{"authenticatorAttachment":"cross-platform","response":{"transports":["usb","nfc"]}}""")
        val id = byteArrayOf(1)
        assertEquals("""["usb","nfc"]""", RecoveryResponse.descriptor(key, id).getJSONArray("transports").toString())
        assertFalse(RecoveryResponse.descriptor(JSONObject(), id).has("transports"))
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

package academy.rawkode.dern

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test

class RecoveryResponseTest {
    private fun assertion(first: Any) = JSONObject().put("clientExtensionResults",
        JSONObject().put("prf", JSONObject().put("results", JSONObject().put("first", first))))

    private val playOrigin = "android:apk-key-hash:I-ROTvuICc4zQQ0Ua8MngnreafzKpNCdGBjUJcoXOOA"
    private val play = java.util.Base64.getUrlDecoder().decode(playOrigin.substringAfterLast(':'))
    private val other = ByteArray(32) { 1 }

    @Test fun publishedPlaySignerIsRequiredInVerifiedLineage() {
        val current = RecoveryResponse.SigningIdentity(listOf(play), emptyList())
        val rotated = RecoveryResponse.SigningIdentity(listOf(other), listOf(play, other))
        for (identity in listOf(current, rotated)) {
            assertEquals(playOrigin, identity.origin)
            identity.checkAssertion(JSONObject().put("origin", playOrigin).toString(), null)
        }
        for (signers in listOf(emptyList(), listOf(play, other), listOf(other))) {
            assertThrows(RecoveryFailure::class.java) {
                RecoveryResponse.SigningIdentity(signers, listOf(other))
            }
        }
    }

    @Test fun pinnedCurrentSignerAllowsOnlyTheOriginalCompatibilityIdentity() {
        val middle = ByteArray(32) { 2 }
        val identity = RecoveryResponse.SigningIdentity(listOf(play), listOf(other, middle, play))
        val original = "android:apk-key-hash:" + RecoveryResponse.encode(other)
        assertEquals(playOrigin, identity.origin)
        assertEquals(original, identity.originalOrigin)
        for (origin in listOf(playOrigin, original)) {
            identity.checkAssertion(JSONObject().put("origin", origin).toString(), null)
        }
        val unlisted = "android:apk-key-hash:" + RecoveryResponse.encode(middle)
        assertThrows(RecoveryFailure::class.java) {
            identity.checkAssertion(JSONObject().put("origin", unlisted).toString(), unlisted)
        }
    }

    @Test fun incompleteHistoryOrAnUnpinnedCurrentSignerCannotAddAnOrigin() {
        for (history in listOf(emptyList(), listOf(play), listOf(other), listOf(play, other))) {
            assertEquals(null, RecoveryResponse.SigningIdentity(listOf(play), history).originalOrigin)
        }
        val rotated = RecoveryResponse.SigningIdentity(listOf(other), listOf(ByteArray(32), play, other))
        assertEquals(null, rotated.originalOrigin)
    }

    @Test fun mismatchReportsOnlySignerCategories() {
        val identity = RecoveryResponse.SigningIdentity(listOf(play), listOf(ByteArray(32) { 2 }, other, play))
        fun rejected(digest: ByteArray, registration: String?): String {
            val origin = "android:apk-key-hash:" + RecoveryResponse.encode(digest)
            val json = JSONObject().put("origin", origin).put("challenge", "secret").toString()
            val failure = assertThrows(RecoveryFailure::class.java) {
                identity.checkAssertion(json, registration)
            }
            assertFalse(failure.description.contains(origin))
            assertFalse(failure.description.contains("secret"))
            return failure.description
        }
        assertEquals("Android origin mismatch (unlisted former signer).", rejected(other, null))
        assertEquals("Android origin mismatch (registration matched Play but verification used an unrelated signer).",
            rejected(ByteArray(32), playOrigin))
    }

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

    @Test fun exactLookupConstrainsOnlyTheId() {
        val request = RecoveryResponse.verificationRequest("dern.rawkode.academy", ByteArray(32), ByteArray(32), byteArrayOf(-1))
        val allowed = request.getJSONArray("allowCredentials")
        assertEquals(1, allowed.length())
        val descriptor = allowed.getJSONObject(0)
        assertEquals("_w", descriptor.getString("id"))
        assertEquals("public-key", descriptor.getString("type"))
        assertFalse(descriptor.has("transports"))
    }

    @Test fun staleAndMissingResultsCanRetryTheSameRegistration() = runBlocking {
        val targets = mutableListOf<String?>()
        val prompts = mutableListOf<Boolean>()
        val saved = JSONObject().put("rawId", "_w")
        val result = RecoveryResponse.enrolledAssertion(byteArrayOf(-1), { target ->
            targets.add(target?.let { RecoveryResponse.encode(it) })
            when (targets.size) {
                1 -> null
                2 -> JSONObject().put("rawId", "AA")
                else -> saved
            }
        }, { mismatch ->
            prompts.add(mismatch)
            if (mismatch) RecoveryResponse.Lookup.EXACT else RecoveryResponse.Lookup.BROWSE
        })
        assertEquals(saved, result)
        assertEquals(listOf("_w", null, "_w"), targets)
        assertEquals(listOf(false, true), prompts)
    }

    @Test fun cancellationAndInvalidResponsesStopVerification() {
        assertThrows(RecoveryFailure::class.java) {
            runBlocking {
                RecoveryResponse.enrolledAssertion(byteArrayOf(-1), { JSONObject().put("rawId", "AA") },
                    { RecoveryResponse.Lookup.CANCEL })
            }
        }
        assertThrows(RecoveryFailure::class.java) {
            runBlocking {
                RecoveryResponse.enrolledAssertion(byteArrayOf(-1), { JSONObject() }, { error("unexpected retry") })
            }
        }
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

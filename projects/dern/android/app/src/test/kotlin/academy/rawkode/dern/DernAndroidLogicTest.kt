package academy.rawkode.dern

import android.view.autofill.AutofillId
import academy.rawkode.dern.autofill.CardFields
import academy.rawkode.dern.autofill.ChromeAutofillHelper
import academy.rawkode.dern.autofill.ChromeThirdPartyMode
import academy.rawkode.dern.autofill.DelayedSaveContext
import academy.rawkode.dern.autofill.IdentityFields
import academy.rawkode.dern.autofill.LoginForm
import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.autofill.isSecretFieldKey
import academy.rawkode.dern.autofill.mergeAppUrlBinding
import academy.rawkode.dern.autofill.prefixFilterPattern
import academy.rawkode.dern.autofill.resolveDelayedUsername
import academy.rawkode.dern.core.PasskeyAssertionResult
import academy.rawkode.dern.core.PasskeyCreatedResult
import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.credential.WebAuthnJson
import academy.rawkode.dern.ui.buildPurgeCompleteBanner
import academy.rawkode.dern.ui.isDidConfirmationMatch
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class DernAndroidLogicTest {
    @Test
    fun pdsPurgeConfirmationRequiresExactDidAndFormatsBanner() {
        val did = "did:plc:aliceaaaaaaaaaaaaaaaaaaa"
        assertFalse(isDidConfirmationMatch("", did))
        assertFalse(isDidConfirmationMatch("did:plc:wrong", did))
        assertFalse(isDidConfirmationMatch(did, ""))
        assertTrue(isDidConfirmationMatch(did, did))
        assertTrue(isDidConfirmationMatch("  $did  ", did))

        val summary = PdsPurgeSummary(
            did = did,
            publicRecordCount = 3u,
            ownedVaultSpaces = listOf("at:space/$did/vault/personal", "at:space/$did/vault/work"),
            pairingSpaces = listOf("at:space/$did/pair/1"),
            sharedVaultSpaces = listOf("at:space/did:plc:bob/vault/shared"),
            spaceRecordCount = 12u,
        )
        val banner = buildPurgeCompleteBanner(summary)
        assertTrue(banner.contains("3 public record(s)"))
        assertTrue(banner.contains("3 owned space(s)"))
        assertTrue(banner.contains("12 space record(s)"))
        assertTrue(banner.contains(did))
    }

    @Test
    fun privilegedAllowlistJsonIsValidAndCoversMajorBrowsers() {
        val raw = TrustedBrowsers.privilegedAllowlistJson()
        val root = JSONObject(raw)
        val apps = root.getJSONArray("apps")
        assertTrue(apps.length() >= 20)

        val sha256ColonHex = Regex("^[0-9A-F]{2}(:[0-9A-F]{2}){31}$")
        val packages = mutableSetOf<String>()
        val buildsByPackage = mutableMapOf<String, MutableSet<String>>()
        for (i in 0 until apps.length()) {
            val app = apps.getJSONObject(i)
            assertEquals("android", app.getString("type"))
            val info = app.getJSONObject("info")
            val pkg = info.getString("package_name")
            assertTrue(pkg.isNotBlank())
            packages += pkg
            val sigs = info.getJSONArray("signatures")
            assertTrue(sigs.length() >= 1)
            val builds = buildsByPackage.getOrPut(pkg) { mutableSetOf() }
            for (j in 0 until sigs.length()) {
                val sigObj = sigs.getJSONObject(j)
                val build = sigObj.getString("build")
                assertTrue("Unexpected build type for $pkg: $build", build == "release" || build == "userdebug")
                builds += build
                val fp = sigObj.getString("cert_fingerprint_sha256")
                assertTrue("Invalid fingerprint format for $pkg: $fp", sha256ColonHex.matches(fp))
            }
        }
        assertTrue("com.android.chrome" in packages)
        assertTrue("com.google.android.gms" in packages)
        assertTrue("app.vanadium.browser" in packages)
        assertTrue("org.mozilla.firefox" in packages)
        assertTrue("com.brave.browser" in packages)
        assertTrue("com.microsoft.emmx" in packages)
        assertTrue("com.sec.android.app.sbrowser" in packages)
        assertEquals(setOf("release", "userdebug"), buildsByPackage["com.android.chrome"])
        assertEquals(setOf("release", "userdebug"), buildsByPackage["org.chromium.chrome"])
        assertEquals(setOf("release", "userdebug"), buildsByPackage["com.google.android.gms"])
    }

    @Test
    fun webAuthnJsonParsesCreateAndGetAndSerializesResponses() {
        val createMissingRpId = """
            {
              "challenge": "AQIDBAUGBwgJCgsMDQ4PEA",
              "rp": {"name": "GitHub"},
              "user": {"id": "dXNlci0x", "name": "alice@example.com", "displayName": "Alice"},
              "pubKeyCredParams": [{"type": "public-key", "alg": -7}],
              "authenticatorSelection": {"userVerification": "required"}
            }
        """.trimIndent()
        assertThrows(IllegalArgumentException::class.java) {
            WebAuthnJson.parseCreate(createMissingRpId, originFallback = null)
        }

        val createValid = """
            {
              "challenge": "AQIDBAUGBwgJCgsMDQ4PEA",
              "rp": {"id": "github.com", "name": "GitHub"},
              "user": {"id": "dXNlci0x", "name": "alice@example.com", "displayName": "Alice"},
              "pubKeyCredParams": [{"type": "public-key", "alg": -7}, {"type": "public-key", "alg": -8}],
              "excludeCredentials": [{"type": "public-key", "id": "ZXhjbHVkZQ"}],
              "authenticatorSelection": {"userVerification": "required"}
            }
        """.trimIndent()
        val parsedCreate = WebAuthnJson.parseCreate(createValid)
        assertEquals("github.com", parsedCreate.rpId)
        assertEquals("GitHub", parsedCreate.rpName)
        assertEquals("alice@example.com", parsedCreate.userName)
        assertEquals("required", parsedCreate.userVerification)
        assertEquals(listOf(-7L, -8L), parsedCreate.pubKeyCredParams)
        assertEquals(listOf("ZXhjbHVkZQ"), parsedCreate.excludeCredentialsB64)

        val regJson = JSONObject(
            WebAuthnJson.registrationResponseJson(
                PasskeyCreatedResult(
                    vault = "at:space/did:plc:x/vault/1",
                    itemId = "item-1",
                    itemName = "GitHub (alice@example.com)",
                    rpId = "github.com",
                    credentialIdB64 = "Y3JlZC0x",
                    attestationObjectB64 = "YXR0ZXN0",
                    authenticatorDataB64 = "YXV0aA",
                    clientDataJson = "{}",
                    clientDataJsonB64 = "Y2xpZW50",
                    publicKeyCoseB64 = "Y29zZQ",
                    publicKeySpkiB64 = "c3BraQ",
                    algorithm = -7L,
                    authenticatorAttachment = "platform",
                    transports = listOf("internal", "hybrid"),
                ),
            ),
        )
        assertEquals("public-key", regJson.getString("type"))
        assertEquals("Y3JlZC0x", regJson.getString("id"))
        assertEquals("platform", regJson.getString("authenticatorAttachment"))
        val regResp = regJson.getJSONObject("response")
        assertEquals("Y2xpZW50", regResp.getString("clientDataJSON"))
        assertEquals("YXR0ZXN0", regResp.getString("attestationObject"))
        assertEquals(2, regResp.getJSONArray("transports").length())

        val getJson = """
            {
              "challenge": "AQIDBAUGBwgJCgsMDQ4PEA",
              "rpId": "example.com",
              "allowCredentials": [{"type": "public-key", "id": "Y3JlZC0x"}],
              "userVerification": "preferred"
            }
        """.trimIndent()
        val parsedGet = WebAuthnJson.parseGet(getJson)
        assertEquals("example.com", parsedGet.rpId)
        assertEquals(listOf("Y3JlZC0x"), parsedGet.allowCredentialsB64)
        assertEquals("preferred", parsedGet.userVerification)

        val assertOut = JSONObject(
            WebAuthnJson.assertionResponseJson(
                PasskeyAssertionResult(
                    vault = "at:space/did:plc:x/vault/1",
                    itemId = "item-1",
                    itemName = "Example",
                    rpId = "example.com",
                    credentialIdB64 = "Y3JlZC0x",
                    userHandleB64 = "dXNlci0x",
                    authenticatorDataB64 = "YXV0aA",
                    clientDataJson = "{}",
                    clientDataJsonB64 = "Y2xpZW50",
                    clientDataHashB64 = "aGFzaA",
                    signatureB64 = "c2ln",
                    signCount = 1u,
                    authenticatorAttachment = "platform",
                ),
            ),
        )
        assertEquals("public-key", assertOut.getString("type"))
        assertEquals("dXNlci0x", assertOut.getJSONObject("response").getString("userHandle"))
    }

    @Test
    fun cardAndIdentityFieldsPartitionCleanlyInLoginForm() {
        val emptyForm = LoginForm(
            usernameIds = emptyList(),
            passwordIds = emptyList(),
            otpIds = emptyList(),
            newPassword = false,
            webDomain = "shop.example",
            webScheme = "https",
            packageName = "com.android.chrome",
            trustedBrowser = true,
            conflictingWebDomain = false,
            username = null,
            password = null,
            cards = CardFields(
                holderIds = emptyList(),
                numberIds = emptyList<AutofillId>(),
            ),
            identity = IdentityFields(),
        )
        assertFalse(emptyForm.hasLogin)
        assertFalse(emptyForm.hasCard)
        assertFalse(emptyForm.hasIdentity)
        assertTrue(emptyForm.isEmpty)
    }

    @Test
    fun parseCreateCandidateHandlesRedactedAndroidCredentialManagerRequests() {
        assertNull(WebAuthnJson.parseCreateCandidate(""))
        assertNull(WebAuthnJson.parseCreateCandidate("   "))
        assertNull(WebAuthnJson.parseCreateCandidate("not json"))

        val emptyObj = WebAuthnJson.parseCreateCandidate("{}")
        assertNotNull(emptyObj)
        assertNull(emptyObj!!.rpId)
        assertNull(emptyObj.rpName)
        assertNull(emptyObj.userName)

        val fallbackOnly = WebAuthnJson.parseCreateCandidate("{}", originFallback = "https://passkeys.io")
        assertNotNull(fallbackOnly)
        assertEquals("passkeys.io", fallbackOnly!!.rpId)

        val rpOnly = WebAuthnJson.parseCreateCandidate("""{"rp":{"id":"passkeys.io"}}""")
        assertNotNull(rpOnly)
        assertEquals("passkeys.io", rpOnly!!.rpId)
        assertNull(rpOnly.rpName)
        assertNull(rpOnly.userName)

        val paramsOnly = WebAuthnJson.parseCreateCandidate("""{"pubKeyCredParams":[{"type":"public-key","alg":-7}]}""")
        assertNotNull(paramsOnly)
        assertNull(paramsOnly!!.rpId)
        assertNull(paramsOnly.rpName)
        assertNull(paramsOnly.userName)

        val fullCandidate = WebAuthnJson.parseCreateCandidate(
            """{"rp":{"id":"passkeys.io","name":"Passkeys.io"},"user":{"displayName":"Alice"}}""",
        )
        assertNotNull(fullCandidate)
        assertEquals("passkeys.io", fullCandidate!!.rpId)
        assertEquals("Passkeys.io", fullCandidate.rpName)
        assertEquals("Alice", fullCandidate.userName)
    }

    @Test
    fun parseCreateAllowsMissingChallengeOnlyWithClientDataHashAndNormalizesBase64Url() {
        val noChallenge = """
            {
              "user": {"id": "dXNlci+x/w==", "name": "alice@example.com"},
              "excludeCredentials": [{"type": "public-key", "id": "ZXhjbHVkZSs/=="}]
            }
        """.trimIndent()

        assertThrows(IllegalArgumentException::class.java) {
            WebAuthnJson.parseCreate(noChallenge, originFallback = "https://passkeys.io", hasClientDataHash = false)
        }

        val withHash = WebAuthnJson.parseCreate(
            noChallenge,
            originFallback = "https://passkeys.io",
            hasClientDataHash = true,
        )
        assertEquals("passkeys.io", withHash.rpId)
        assertEquals("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", withHash.challengeB64)
        assertEquals("dXNlci-x_w", withHash.userHandleB64)
        assertEquals(listOf("ZXhjbHVkZSs_"), withHash.excludeCredentialsB64)

        val getParsed = WebAuthnJson.parseGet(
            """{"challenge":"AQID+w/=","allowCredentials":[{"type":"public-key","id":"Y3JlZC+1/w=="}]}""",
            originFallback = "https://passkeys.io",
        )
        assertEquals("passkeys.io", getParsed.rpId)
        assertEquals("AQID-w_", getParsed.challengeB64)
        assertEquals(listOf("Y3JlZC-1_w"), getParsed.allowCredentialsB64)

        val regWithEmptyClientData = JSONObject(
            WebAuthnJson.registrationResponseJson(
                PasskeyCreatedResult(
                    vault = "at:space/did:plc:x/vault/1",
                    itemId = "item-1",
                    itemName = "passkeys.io (alice)",
                    rpId = "passkeys.io",
                    credentialIdB64 = "Y3JlZC0x",
                    attestationObjectB64 = "YXR0ZXN0",
                    authenticatorDataB64 = "YXV0aA",
                    clientDataJson = "",
                    clientDataJsonB64 = "",
                    publicKeyCoseB64 = "Y29zZQ",
                    publicKeySpkiB64 = "c3BraQ",
                    algorithm = -7L,
                    authenticatorAttachment = "platform",
                    transports = listOf("internal", "hybrid"),
                ),
            ),
        )
        assertEquals("e30", regWithEmptyClientData.getJSONObject("response").getString("clientDataJSON"))
    }

    @Test
    fun `prefixFilterPattern matches case-insensitive prefixes and escapes regex metacharacters`() {
        val pattern = requireNotNull(prefixFilterPattern("alice@example.com", "Example Bank"))
        assertTrue(pattern.matcher("").matches())
        assertTrue(pattern.matcher("a").matches())
        assertTrue(pattern.matcher("ALICE@").matches())
        assertTrue(pattern.matcher("alice@example.com").matches())
        assertTrue(pattern.matcher("ex").matches())
        assertTrue(pattern.matcher("example bank").matches())
        assertFalse(pattern.matcher("bob").matches())
        assertFalse(pattern.matcher("alice@example.org").matches())
        assertFalse(pattern.matcher("Example Bank!").matches())

        val special = requireNotNull(prefixFilterPattern("a+b(c)[d].e", "^$\\"))
        assertTrue(special.matcher("").matches())
        assertTrue(special.matcher("a+").matches())
        assertTrue(special.matcher("a+b(c)").matches())
        assertTrue(special.matcher("^$").matches())
        assertFalse(special.matcher("ac").matches())

        assertEquals(null, prefixFilterPattern(null, "   ", ""))
    }

    @Test
    fun `resolveDelayedUsername carries origin-matched screen1 username and blocks cross-origin leakage`() {
        val screen2Login = DelayedSaveContext(
            packageName = "com.android.chrome",
            webDomain = "auth.example.com",
            webScheme = "https",
            conflictingWebDomain = false,
            username = null,
        )
        val screen1Matching = DelayedSaveContext(
            packageName = "com.android.chrome",
            webDomain = "auth.example.com",
            webScheme = "https",
            conflictingWebDomain = false,
            username = "alice@example.com",
        )
        val screen1OtherDomain = DelayedSaveContext(
            packageName = "com.android.chrome",
            webDomain = "evil.example.net",
            webScheme = "https",
            conflictingWebDomain = false,
            username = "mallory@evil.net",
        )
        val screen1HttpScheme = DelayedSaveContext(
            packageName = "com.android.chrome",
            webDomain = "auth.example.com",
            webScheme = "http",
            conflictingWebDomain = false,
            username = "http-user",
        )
        val screen1OtherApp = DelayedSaveContext(
            packageName = "com.other.app",
            webDomain = "auth.example.com",
            webScheme = "https",
            conflictingWebDomain = false,
            username = "other-app-user",
        )

        assertEquals(
            "alice@example.com",
            resolveDelayedUsername(
                screen2Login,
                listOf(screen1OtherDomain, screen1HttpScheme, screen1OtherApp, screen1Matching),
            ),
        )

        // Never falls back across origins/schemes/packages when no matching context exists.
        assertEquals(
            null,
            resolveDelayedUsername(
                screen2Login,
                listOf(screen1OtherDomain, screen1HttpScheme, screen1OtherApp),
            ),
        )

        // Never resolves when latest context has conflicting webDomains.
        assertEquals(
            null,
            resolveDelayedUsername(
                screen2Login.copy(conflictingWebDomain = true, username = "direct"),
                listOf(screen1Matching),
            ),
        )

        // Uses direct username immediately when present on latest screen without conflicts.
        assertEquals(
            "direct@example.com",
            resolveDelayedUsername(
                screen2Login.copy(username = "direct@example.com"),
                listOf(screen1Matching),
            ),
        )
    }

    @Test
    fun `ChromeAutofillHelper parseThirdPartyState maps ContentProvider integers`() {
        assertEquals(ChromeThirdPartyMode.ENABLED, ChromeAutofillHelper.parseThirdPartyState(1))
        assertEquals(ChromeThirdPartyMode.DISABLED, ChromeAutofillHelper.parseThirdPartyState(0))
        assertEquals(ChromeThirdPartyMode.UNKNOWN, ChromeAutofillHelper.parseThirdPartyState(null))
        assertEquals(ChromeThirdPartyMode.UNKNOWN, ChromeAutofillHelper.parseThirdPartyState(2))
    }

    @Test
    fun `mergeAppUrlBinding deduplicates androidapp URLs against primary and secondary bindings`() {
        val appUrl = "androidapp://com.example.bank"
        assertTrue(
            mergeAppUrlBinding(
                existingPrimaryUrl = "https://bank.example.com",
                existingUrls = listOf("https://m.bank.example.com" to "exact"),
                appUrl = appUrl,
            ),
        )
        assertFalse(
            mergeAppUrlBinding(
                existingPrimaryUrl = "  androidapp://com.example.bank  ",
                existingUrls = emptyList(),
                appUrl = appUrl,
            ),
        )
        assertFalse(
            mergeAppUrlBinding(
                existingPrimaryUrl = "https://bank.example.com",
                existingUrls = listOf(appUrl to "exact"),
                appUrl = appUrl,
            ),
        )
        assertFalse(
            mergeAppUrlBinding(
                existingPrimaryUrl = null,
                existingUrls = emptyList(),
                appUrl = "   ",
            ),
        )
    }

    @Test
    fun `isSecretFieldKey masks secrets and exposes safe non-secret field keys`() {
        for (secretKey in listOf("password", "Secret", " API_KEY ", "cvv", "totp", "private_key")) {
            assertTrue("expected secret key: $secretKey", isSecretFieldKey(secretKey))
        }
        for (plainKey in listOf("username", "email", "host", "database", "url")) {
            assertFalse("expected non-secret key: $plainKey", isSecretFieldKey(plainKey))
        }
    }

    @Test
    fun `empty LoginForm disables manual and otpOnly flags by default`() {
        val empty = LoginForm(
            usernameIds = emptyList(),
            passwordIds = emptyList(),
            otpIds = emptyList(),
            newPassword = false,
            webDomain = null,
            webScheme = null,
            packageName = null,
            trustedBrowser = false,
            conflictingWebDomain = false,
            username = null,
            password = null,
        )
        assertFalse(empty.hasManual)
        assertFalse(empty.isOtpOnly)
        assertTrue(empty.isEmpty)
    }
}

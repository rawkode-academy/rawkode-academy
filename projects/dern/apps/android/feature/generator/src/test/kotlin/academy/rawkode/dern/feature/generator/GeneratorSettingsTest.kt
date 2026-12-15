package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.SshKeyAlgorithm
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The saved defaults read the Flutter build's `generatorPrefsJson` and map to Rust's options. */
class GeneratorSettingsTest {
    /** A document as the Flutter build's `GeneratorSettings.toJsonString` wrote it. */
    private val flutterDocument = """
        {"defaultKind":"sshMldsa44Ed25519","passwordLength":24,"uppercase":true,"lowercase":false,
        "digits":true,"symbols":false,"excludeAmbiguous":false,"customCharset":"","passphraseWords":7,
        "passphraseSeparator":".","passphraseCase":"title","passphraseNumber":true,"passphraseSymbol":false,
        "pinLength":8,"pinAvoidTrivial":false,"tokenFormat":"hex","tokenByteLen":48,"tokenPrefix":"dern_",
        "sshAlgorithm":"sshMldsa44Ed25519","sshComment":"alice@phone"}
    """.trimIndent()

    @Test
    fun theFlutterBuildsDocumentIsReadUnchanged() {
        val settings = GeneratorSettings.fromJson(flutterDocument)!!

        assertEquals(
            GeneratorSettings(
                kind = GeneratorKind.SshMldsa44Ed25519,
                passwordLength = 24,
                uppercase = true,
                lowercase = false,
                digits = true,
                symbols = false,
                excludeAmbiguous = false,
                customCharset = "",
                passphraseWords = 7,
                passphraseSeparator = ".",
                passphraseCase = PassphraseCase.Title,
                passphraseNumber = true,
                passphraseSymbol = false,
                pinLength = 8,
                pinAvoidTrivial = false,
                tokenFormat = TokenFormat.Hex,
                tokenByteLength = 48,
                tokenPrefix = "dern_",
                sshKind = GeneratorKind.SshMldsa44Ed25519,
                sshComment = "alice@phone",
            ),
            settings,
        )
    }

    @Test
    fun savedSettingsReadBackTheSame() {
        val settings = GeneratorSettings(
            kind = GeneratorKind.ApiToken,
            passwordLength = 40,
            symbols = false,
            customCharset = "äö",
            passphraseSeparator = " ",
            passphraseCase = PassphraseCase.RandomWord,
            tokenFormat = TokenFormat.UuidV4,
            tokenByteLength = 16,
            sshKind = GeneratorKind.SshMldsa44Ed25519,
            sshComment = "bob@laptop",
        )

        assertEquals(settings, GeneratorSettings.fromJson(settings.toJson()))
    }

    @Test
    fun outOfRangeMistypedAndUnknownValuesFallBackAsTheFlutterBuildDid() {
        val settings = GeneratorSettings.fromJson(
            """
            {"defaultKind":"rot13","passwordLength":4000,"uppercase":"yes","lowercase":false,"digits":false,
            "symbols":false,"customCharset":" ","passphraseWords":1,"passphraseCase":"shouting","pinLength":2,
            "tokenFormat":"base32","tokenByteLen":1e9,"sshAlgorithm":"password","sshComment":7}
            """.trimIndent(),
        )!!

        assertEquals(GeneratorKind.Password, settings.kind)
        assertEquals(128, settings.passwordLength)
        assertEquals("a mistyped key keeps its default", true, settings.uppercase)
        assertEquals(3, settings.passphraseWords)
        assertEquals(PassphraseCase.Lower, settings.passphraseCase)
        assertEquals(4, settings.pinLength)
        assertEquals(TokenFormat.Base64Url, settings.tokenFormat)
        assertEquals(64, settings.tokenByteLength)
        assertEquals("only an SSH kind is remembered as the SSH kind", GeneratorKind.SshEd25519, settings.sshKind)
        assertEquals("", settings.sshComment)
    }

    @Test
    fun aDocumentWithNoCharacterClassGetsLowercase() {
        val settings = GeneratorSettings.fromJson(
            """{"uppercase":false,"lowercase":false,"digits":false,"symbols":false,"customCharset":""}""",
        )!!

        assertEquals(true, settings.lowercase)
    }

    @Test
    fun anythingButAJsonObjectIsNoDocument() {
        assertNull(GeneratorSettings.fromJson(null))
        assertNull(GeneratorSettings.fromJson(" "))
        assertNull(GeneratorSettings.fromJson("not json"))
        assertNull(GeneratorSettings.fromJson("[1, 2]"))
    }

    @Test
    fun everyKindMapsToTheRustCallThatGeneratesIt() {
        val settings = GeneratorSettings(
            passwordLength = 200,
            customCharset = "  ",
            tokenPrefix = " dern_ ",
            sshComment = " alice@phone ",
        )

        assertEquals(
            GeneratorRequest.Secret(
                GeneratorParams.Password(128u, true, true, true, true, true, null),
            ),
            settings.request(),
        )
        assertEquals(
            GeneratorRequest.Secret(GeneratorParams.Passphrase(6u, "-", "lower", false, false)),
            settings.selecting(GeneratorKind.Passphrase).request(),
        )
        assertEquals(
            GeneratorRequest.Secret(GeneratorParams.Pin(6u, true)),
            settings.selecting(GeneratorKind.Pin).request(),
        )
        assertEquals(
            GeneratorRequest.Secret(GeneratorParams.ApiToken("base64Url", 32u, "dern_")),
            settings.selecting(GeneratorKind.ApiToken).request(),
        )
        assertEquals(
            GeneratorRequest.SshKey(SshKeyAlgorithm.ED25519, "alice@phone"),
            settings.selecting(GeneratorKind.SshEd25519).request(),
        )
        assertEquals(
            GeneratorRequest.SshKey(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone"),
            settings.selecting(GeneratorKind.SshMldsa44Ed25519).request(),
        )
    }

    @Test
    fun selectingAPasswordKeepsTheRememberedSshKind() {
        val settings = GeneratorSettings().selecting(GeneratorKind.SshMldsa44Ed25519).selecting(GeneratorKind.Pin)

        assertEquals(GeneratorKind.Pin, settings.kind)
        assertEquals(GeneratorKind.SshMldsa44Ed25519, settings.sshKind)
    }
}

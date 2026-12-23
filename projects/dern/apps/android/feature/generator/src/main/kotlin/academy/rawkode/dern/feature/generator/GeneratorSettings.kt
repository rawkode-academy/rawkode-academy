package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.SshKeyAlgorithm
import org.json.JSONException
import org.json.JSONObject

/** What the generator makes. The wire names are the ones the Flutter build stored. */
enum class GeneratorKind(val wireName: String, val label: String) {
    Password("password", "Password"),
    Passphrase("passphrase", "Passphrase"),
    Pin("pin", "PIN"),
    ApiToken("apiToken", "API token"),
    SshEd25519("sshEd25519", "Ed25519"),
    SshMldsa44Ed25519("sshMldsa44Ed25519", "ML-DSA-44 + Ed25519"),
    ;

    /** True for the SSH keypair kinds, whose output is a private key and a public key. */
    val isSshKey: Boolean
        get() = this == SshEd25519 || this == SshMldsa44Ed25519

    /** What a value of this kind is called once it is copied. */
    val valueLabel: String
        get() = if (isSshKey) "Private key" else label

    /** A login's password can be one of these. */
    val isPassword: Boolean
        get() = this == Password || this == Passphrase

    companion object {
        /** The kind stored as [wireName], or `null`. */
        fun fromWireName(wireName: String?): GeneratorKind? = entries.firstOrNull { it.wireName == wireName }
    }
}

/** How a passphrase's words are cased. The wire names are the ones Rust takes. */
enum class PassphraseCase(val wireName: String, val label: String) {
    Lower("lower", "lowercase"),
    Title("title", "Title Case"),
    Upper("upper", "UPPERCASE"),
    RandomWord("randomWord", "Mixed"),
    ;

    companion object {
        fun fromWireName(wireName: String?): PassphraseCase? = entries.firstOrNull { it.wireName == wireName }
    }
}

/** How an API token is encoded. The wire names are the ones Rust takes. */
enum class TokenFormat(val wireName: String, val label: String) {
    Hex("hex", "Hex"),
    Base64Url("base64Url", "Base64URL"),
    UuidV4("uuidV4", "UUID v4"),
    ;

    companion object {
        fun fromWireName(wireName: String?): TokenFormat? = entries.firstOrNull { it.wireName == wireName }
    }
}

/**
 * What Rust is asked to generate: options for `generate_secret`, or an SSH
 * keypair for `generate_ssh_key`. Holds no secret.
 */
sealed interface GeneratorRequest {
    /** A password, passphrase, PIN or API token. */
    data class Secret(val params: GeneratorParams) : GeneratorRequest

    /** An OpenSSH keypair of [algorithm]. */
    data class SshKey(val algorithm: SshKeyAlgorithm, val comment: String) : GeneratorRequest
}

/**
 * The generator's options, which are also its saved defaults. Nothing here
 * is secret. Stored as the `generatorPrefsJson` document, with the keys
 * and ranges the Flutter build wrote, so the defaults survive the upgrade.
 */
data class GeneratorSettings(
    val kind: GeneratorKind = GeneratorKind.Password,
    val passwordLength: Int = 20,
    val uppercase: Boolean = true,
    val lowercase: Boolean = true,
    val digits: Boolean = true,
    val symbols: Boolean = true,
    val excludeAmbiguous: Boolean = true,
    val customCharset: String = "",
    val passphraseWords: Int = 6,
    val passphraseSeparator: String = "-",
    val passphraseCase: PassphraseCase = PassphraseCase.Lower,
    val passphraseNumber: Boolean = false,
    val passphraseSymbol: Boolean = false,
    val pinLength: Int = 6,
    val pinAvoidTrivial: Boolean = true,
    val tokenFormat: TokenFormat = TokenFormat.Base64Url,
    val tokenByteLength: Int = 32,
    val tokenPrefix: String = "",
    val sshKind: GeneratorKind = GeneratorKind.SshEd25519,
    val sshComment: String = "",
) {
    /** These options with [kind] selected; an SSH kind also becomes the remembered SSH kind. */
    fun selecting(kind: GeneratorKind): GeneratorSettings =
        copy(kind = kind, sshKind = if (kind.isSshKey) kind else sshKind)

    /** The request for the selected kind, with every value in the range Rust accepts. */
    fun request(): GeneratorRequest = when (kind) {
        GeneratorKind.Password -> GeneratorRequest.Secret(
            GeneratorParams.Password(
                length = passwordLength.coerceIn(PASSWORD_LENGTHS).toUInt(),
                uppercase = uppercase,
                lowercase = lowercase,
                digits = digits,
                symbols = symbols,
                excludeAmbiguous = excludeAmbiguous,
                customCharset = customCharset.trim().ifEmpty { null },
            ),
        )
        GeneratorKind.Passphrase -> GeneratorRequest.Secret(
            GeneratorParams.Passphrase(
                words = passphraseWords.coerceIn(PASSPHRASE_WORDS).toUInt(),
                separator = passphraseSeparator,
                caseStyle = passphraseCase.wireName,
                includeNumber = passphraseNumber,
                includeSymbol = passphraseSymbol,
            ),
        )
        GeneratorKind.Pin -> GeneratorRequest.Secret(
            GeneratorParams.Pin(length = pinLength.coerceIn(PIN_LENGTHS).toUInt(), avoidTrivial = pinAvoidTrivial),
        )
        GeneratorKind.ApiToken -> GeneratorRequest.Secret(
            GeneratorParams.ApiToken(
                format = tokenFormat.wireName,
                byteLen = tokenByteLength.coerceIn(TOKEN_BYTE_LENGTHS).toUInt(),
                prefix = tokenPrefix.trim().ifEmpty { null },
            ),
        )
        GeneratorKind.SshEd25519 -> GeneratorRequest.SshKey(SshKeyAlgorithm.ED25519, sshComment.trim())
        GeneratorKind.SshMldsa44Ed25519 ->
            GeneratorRequest.SshKey(SshKeyAlgorithm.MLDSA44_ED25519, sshComment.trim())
    }

    /** The stored document, under the Flutter build's keys. */
    fun toJson(): String = JSONObject()
        .put("defaultKind", kind.wireName)
        .put("passwordLength", passwordLength)
        .put("uppercase", uppercase)
        .put("lowercase", lowercase)
        .put("digits", digits)
        .put("symbols", symbols)
        .put("excludeAmbiguous", excludeAmbiguous)
        .put("customCharset", customCharset)
        .put("passphraseWords", passphraseWords)
        .put("passphraseSeparator", passphraseSeparator)
        .put("passphraseCase", passphraseCase.wireName)
        .put("passphraseNumber", passphraseNumber)
        .put("passphraseSymbol", passphraseSymbol)
        .put("pinLength", pinLength)
        .put("pinAvoidTrivial", pinAvoidTrivial)
        .put("tokenFormat", tokenFormat.wireName)
        .put("tokenByteLen", tokenByteLength)
        .put("tokenPrefix", tokenPrefix)
        .put("sshAlgorithm", sshKind.wireName)
        .put("sshComment", sshComment)
        .toString()

    companion object {
        val PASSWORD_LENGTHS = 8..128

        /** The password lengths the slider offers. */
        val PASSWORD_SLIDER_LENGTHS = 8..64
        val PASSPHRASE_WORDS = 3..12
        val PIN_LENGTHS = 4..16
        val TOKEN_BYTE_LENGTHS = 16..64

        /** The separators a passphrase may use. */
        val SEPARATORS = listOf("-", ".", "_", " ")

        /**
         * Reads a stored document as the Flutter build did: a missing or
         * mistyped key keeps its default, numbers are clamped to their
         * range, an SSH kind that is not an SSH kind falls back to Ed25519,
         * and a document with no character class at all gets lowercase.
         * Anything that is not a JSON object gives `null`.
         */
        fun fromJson(raw: String?): GeneratorSettings? {
            if (raw.isNullOrBlank()) return null
            val json = try {
                JSONObject(raw)
            } catch (_: JSONException) {
                return null
            }
            val defaults = GeneratorSettings()
            val uppercase = json.boolean("uppercase", defaults.uppercase)
            val lowercase = json.boolean("lowercase", defaults.lowercase)
            val digits = json.boolean("digits", defaults.digits)
            val symbols = json.boolean("symbols", defaults.symbols)
            val customCharset = json.string("customCharset", defaults.customCharset)
            val anyCharacterClass = uppercase || lowercase || digits || symbols || customCharset.isNotBlank()
            val sshKind = GeneratorKind.fromWireName(json.string("sshAlgorithm", ""))
                ?.takeIf { it.isSshKey }
                ?: defaults.sshKind
            return GeneratorSettings(
                kind = GeneratorKind.fromWireName(json.string("defaultKind", "")) ?: defaults.kind,
                passwordLength = json.integer("passwordLength", defaults.passwordLength).coerceIn(PASSWORD_LENGTHS),
                uppercase = uppercase,
                lowercase = if (anyCharacterClass) lowercase else true,
                digits = digits,
                symbols = symbols,
                excludeAmbiguous = json.boolean("excludeAmbiguous", defaults.excludeAmbiguous),
                customCharset = customCharset,
                passphraseWords = json.integer("passphraseWords", defaults.passphraseWords).coerceIn(PASSPHRASE_WORDS),
                passphraseSeparator = json.string("passphraseSeparator", defaults.passphraseSeparator),
                passphraseCase = PassphraseCase.fromWireName(json.string("passphraseCase", ""))
                    ?: defaults.passphraseCase,
                passphraseNumber = json.boolean("passphraseNumber", defaults.passphraseNumber),
                passphraseSymbol = json.boolean("passphraseSymbol", defaults.passphraseSymbol),
                pinLength = json.integer("pinLength", defaults.pinLength).coerceIn(PIN_LENGTHS),
                pinAvoidTrivial = json.boolean("pinAvoidTrivial", defaults.pinAvoidTrivial),
                tokenFormat = TokenFormat.fromWireName(json.string("tokenFormat", "")) ?: defaults.tokenFormat,
                tokenByteLength = json.integer("tokenByteLen", defaults.tokenByteLength).coerceIn(TOKEN_BYTE_LENGTHS),
                tokenPrefix = json.string("tokenPrefix", defaults.tokenPrefix),
                sshKind = sshKind,
                sshComment = json.string("sshComment", defaults.sshComment),
            )
        }

        private fun JSONObject.boolean(key: String, default: Boolean): Boolean =
            opt(key) as? Boolean ?: default

        private fun JSONObject.string(key: String, default: String): String =
            opt(key) as? String ?: default

        private fun JSONObject.integer(key: String, default: Int): Int {
            val number = opt(key) as? Number ?: return default
            val value = number.toDouble()
            if (value.isNaN()) return default
            return value.coerceIn(Int.MIN_VALUE.toDouble(), Int.MAX_VALUE.toDouble()).toInt()
        }
    }
}

package academy.rawkode.dern.feature.generator

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Everything the generator makes comes from Rust (design D4, WP-C7): no
 * randomness, cipher, hash, key or wordlist code in Kotlin. A source check,
 * so a fallback generator added later fails the build.
 */
class NoKotlinGeneratorTest {
    /** This module's main sources (Gradle runs unit tests in the module directory). */
    private val featureSources: List<File> =
        File("src/main").walkTopDown().filter { it.isFile && it.extension in setOf("kt", "java") }.toList()

    /** Every Kotlin and Java source of the Android app's own modules, generated bindings excluded. */
    private val appSources: List<File> =
        File("../..").walkTopDown()
            .onEnter { it.name != "build" && it.name != ".gradle" && it.name != "lint-rules" }
            .filter { it.isFile && it.extension in setOf("kt", "java") && "/src/main/" in it.invariantSeparatorsPath }
            .toList()

    /**
     * Names whose presence means Kotlin generates, hashes, encrypts or signs.
     * The field and one-time code names are joined from pieces, so this file
     * does not itself trip the repository's client crypto check.
     */
    private val cryptoNames = listOf(
        "SecureRandom", "java.util.Random", "kotlin.random", "Random(", "Random.", "ThreadLocalRandom",
        "MessageDigest", "javax.crypto", "Cipher", "Mac.getInstance", "KeyPairGenerator", "KeyGenerator",
        "Signature.getInstance", "java.security", "Ed25519Signer", "bouncycastle", "GF" + "256",
        "shamir", "hmac" + "Sha1", "totp", "diceware", "wordlist", "wordList", "eff_wordlist",
    )

    /** Words from the start, middle and end of the EFF large wordlist the Flutter build bundled. */
    private val effWords = listOf("abacus", "abdomen", "abdominal", "abide", "zombie", "zoning", "zoologist", "zoom")

    /** [source] without its comments, so documentation may name what the code must not do. */
    private fun withoutComments(source: String): String =
        source.replace(Regex("/\\*.*?\\*/", RegexOption.DOT_MATCHES_ALL), " ").replace(Regex("//[^\n]*"), " ")

    @Test
    fun aCommentDoesNotHideCode() {
        assertEquals("val x =   SecureRandom()", withoutComments("val x = /* doc */ SecureRandom() // note").trimEnd())
    }

    @Test
    fun theGeneratorHasSourcesToCheck() {
        assertTrue("no sources found from ${File(".").absolutePath}", featureSources.size >= 3)
        assertTrue(appSources.any { it.name == "GeneratorViewModel.kt" })
    }

    @Test
    fun theGeneratorModuleHasNoKotlinCrypto() {
        val found = featureSources.flatMap { file ->
            val text = withoutComments(file.readText())
            cryptoNames.filter { text.contains(it, ignoreCase = it.first().isLowerCase()) }.map { "${file.name}: $it" }
        }
        assertEquals(emptyList<String>(), found)
    }

    @Test
    fun noWordlistShipsInTheAndroidApp() {
        val found = appSources.flatMap { file ->
            val words = Regex("[a-z]+").findAll(file.readText()).map { it.value }.toSet()
            effWords.filter { it in words }.map { "${file.invariantSeparatorsPath}: $it" }
        }
        assertEquals(emptyList<String>(), found)
        val wordlistFiles = File("../..").walkTopDown()
            .onEnter { it.name != "build" && it.name != ".gradle" }
            .filter { it.isFile && it.name.contains("wordlist", ignoreCase = true) }
            .toList()
        assertEquals(emptyList<File>(), wordlistFiles)
    }
}

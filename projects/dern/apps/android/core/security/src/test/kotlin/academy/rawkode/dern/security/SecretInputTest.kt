package academy.rawkode.dern.security

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class SecretInputTest {
    @Test
    fun useHandsOverTheCharactersAndWipesThemAfterwards() {
        val characters = "hunter22".toCharArray()
        val secret = SecretInput.adopt(characters)

        val seen = secret.use { String(it) }

        assertEquals("hunter22", seen)
        assertTrue(secret.isWiped)
        assertArrayEquals(CharArray(8), characters)
    }

    @Test
    fun useWipesTheCharactersWhenTheBlockThrows() {
        val characters = "hunter22".toCharArray()
        val secret = SecretInput.adopt(characters)

        try {
            secret.use { throw IllegalStateException("refused") }
            fail("expected the block's exception")
        } catch (_: IllegalStateException) {
        }

        assertTrue(secret.isWiped)
        assertArrayEquals(CharArray(8), characters)
    }

    @Test
    fun matchingComparesWithoutUsingEitherSecret() {
        val first = SecretInput.adopt("correct horse".toCharArray())
        val same = SecretInput.adopt("correct horse".toCharArray())
        val other = SecretInput.adopt("correct horsf".toCharArray())
        val shorter = SecretInput.adopt("correct".toCharArray())

        assertTrue(first.sameCharactersAs(same))
        assertFalse(first.sameCharactersAs(other))
        assertFalse(first.sameCharactersAs(shorter))
        assertFalse(first.isWiped)
        assertFalse(same.isWiped)
        assertEquals("correct horse", first.use { String(it) })

        // A wiped secret matches nothing, not even another wiped one.
        same.wipe()
        assertFalse(first.sameCharactersAs(same))
        assertFalse(same.sameCharactersAs(SecretInput.adopt(CharArray(0)).also { it.wipe() }))
    }

    @Test
    fun aSecretCannotBeUsedTwice() {
        val secret = SecretInput.adopt("once".toCharArray())
        secret.use { }

        try {
            secret.use { }
            fail("a wiped secret must not be readable")
        } catch (_: IllegalStateException) {
        }
    }

    @Test
    fun toStringNeverPrintsTheSecret() {
        val secret = SecretInput.adopt("correct horse".toCharArray())

        assertFalse(secret.toString().contains("correct"))
        assertEquals("SecretInput(13 characters)", secret.toString())
        secret.wipe()
        assertEquals("SecretInput(wiped)", secret.toString())
        assertEquals(0, secret.length)
    }

    @Test
    fun comparingTwoSecretsUsesNeitherUp() {
        val passphrase = SecretInput.adopt("correct horse".toCharArray())
        val confirmation = SecretInput.adopt("correct horse".toCharArray())

        assertTrue(passphrase.sameCharactersAs(confirmation))
        assertFalse(passphrase.isWiped)
        assertFalse(confirmation.isWiped)
        assertEquals("correct horse", passphrase.use { String(it) })
    }

    @Test
    fun differentOrWipedSecretsDoNotMatch() {
        val passphrase = SecretInput.adopt("correct horse".toCharArray())

        assertFalse(passphrase.sameCharactersAs(SecretInput.adopt("correct horsE".toCharArray())))
        assertFalse(passphrase.sameCharactersAs(SecretInput.adopt("correct".toCharArray())))
        val wiped = SecretInput.adopt("correct horse".toCharArray()).also { it.wipe() }
        assertFalse(passphrase.sameCharactersAs(wiped))
        assertFalse(wiped.sameCharactersAs(passphrase))
    }
}

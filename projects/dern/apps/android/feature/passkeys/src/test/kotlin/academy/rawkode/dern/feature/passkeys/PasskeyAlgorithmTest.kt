package academy.rawkode.dern.feature.passkeys

import org.junit.Assert.assertEquals
import org.junit.Test

/** The Create dialog's algorithms, in the Flutter app's order, with their COSE identifiers. */
class PasskeyAlgorithmTest {
    @Test
    fun theChoicesAreTheFlutterAppsWithMlDsa65First() {
        assertEquals(
            listOf("ML-DSA-65" to -49L, "ML-DSA-44" to -48L, "ML-DSA-87" to -50L, "ES256" to -7L, "EdDSA" to -8L),
            PasskeyAlgorithm.entries.map { it.label to it.coseIdentifier },
        )
        assertEquals(PasskeyAlgorithm.MlDsa65, PasskeyAlgorithm.Default)
    }

    @Test
    fun aStoredPasskeysBadgeNamesItsAlgorithm() {
        assertEquals("ML-DSA-87", PasskeyAlgorithm.labelOf(-50L))
        assertEquals("EdDSA", PasskeyAlgorithm.labelOf(-8L))
        assertEquals("RS256", PasskeyAlgorithm.labelOf(-257L))
        assertEquals("COSE -999", PasskeyAlgorithm.labelOf(-999L))
    }
}

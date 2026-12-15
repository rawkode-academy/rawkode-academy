package academy.rawkode.dern.feature.passkeys

/**
 * The signature algorithms a passkey created in the app can use, in the
 * order the Create dialog lists them, with their COSE identifiers. The
 * post-quantum ML-DSA-65 is the default, as in the Flutter app.
 */
enum class PasskeyAlgorithm(val coseIdentifier: Long, val label: String) {
    MlDsa65(-49L, "ML-DSA-65"),
    MlDsa44(-48L, "ML-DSA-44"),
    MlDsa87(-50L, "ML-DSA-87"),
    Es256(-7L, "ES256"),
    EdDsa(-8L, "EdDSA"),
    ;

    companion object {
        /** The algorithm the Create dialog starts with. */
        val Default: PasskeyAlgorithm = MlDsa65

        /** RS256, which an imported passkey may use but the app never creates. */
        private const val RS256: Long = -257L

        /** The badge for a stored passkey's [coseIdentifier]. */
        fun labelOf(coseIdentifier: Long): String =
            entries.firstOrNull { it.coseIdentifier == coseIdentifier }?.label
                ?: if (coseIdentifier == RS256) "RS256" else "COSE $coseIdentifier"
    }
}

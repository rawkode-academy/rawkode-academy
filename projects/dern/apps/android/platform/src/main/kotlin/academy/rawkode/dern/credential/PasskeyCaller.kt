package academy.rawkode.dern.credential

/**
 * Who asked the credential provider for a passkey, as Android reported it,
 * before Rust derives the WebAuthn origin from it (`CallerInfo`, WP-C5).
 * Kotlin never states an origin: a browser's stated origin goes to Rust,
 * which accepts it only from a package and certificate on its
 * privileged-browser list, and an app's origin is Rust's
 * `android:apk-key-hash:` once the relying party's asset links allow it.
 */
sealed interface PasskeyCaller {
    /** A native app, by package and signing-certificate digests (current first). */
    data class App(
        val packageName: String,
        val certSha256s: List<String>,
        val multipleSigners: Boolean,
    ) : PasskeyCaller

    /** A browser that stated the page's origin. */
    data class Browser(
        val packageName: String,
        val certSha256s: List<String>,
        val statedOrigin: String,
    ) : PasskeyCaller

    /** A caller refused before Rust is asked. */
    data class Refused(val reason: String) : PasskeyCaller

    companion object {
        /**
         * The caller from what `CallingAppInfo` reported: [originPopulated]
         * says the caller stated an origin, and [statedOrigin] is that
         * origin as AndroidX read it with Rust's privileged-browser list,
         * `null` when AndroidX refused it. A caller that stated an origin
         * the list refused is never treated as an app instead.
         */
        fun of(
            packageName: String?,
            certSha256s: List<String>,
            multipleSigners: Boolean,
            originPopulated: Boolean,
            statedOrigin: String?,
        ): PasskeyCaller {
            val pkg = packageName?.trim().orEmpty()
            if (pkg.isEmpty()) return Refused("Missing calling application identity")
            val certs = certSha256s.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
            if (originPopulated) {
                val origin = statedOrigin?.trim().orEmpty()
                if (origin.isEmpty()) return Refused("Untrusted caller attempted to specify an origin")
                if (certs.isEmpty()) return Refused("Missing APK signing certificates for $pkg")
                return Browser(pkg, certs, origin)
            }
            if (certs.isEmpty()) return Refused("Missing APK signing certificates for $pkg")
            return App(pkg, certs, multipleSigners)
        }
    }
}

/**
 * What to show as the requester of a passkey ceremony: the origin Rust
 * derived, which names the page for a browser and the app's key hash for
 * an app, with the app's package alongside.
 */
fun passkeyRequesterLabel(caller: PasskeyCaller, derivedOrigin: String): String = when (caller) {
    is PasskeyCaller.Browser -> derivedOrigin
    is PasskeyCaller.App -> "${caller.packageName} ($derivedOrigin)"
    is PasskeyCaller.Refused -> ""
}

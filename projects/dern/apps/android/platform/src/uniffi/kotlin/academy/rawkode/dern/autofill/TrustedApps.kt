package academy.rawkode.dern.autofill

import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException

/**
 * Whether the user trusts [packageName], signed with [certs], to name the
 * website it shows. Rust keeps the list and decides again at each release:
 * this settles only what a sheet offers and shows. False while Dern is locked.
 */
internal suspend fun userTrusts(client: DernClient, packageName: String?, certs: List<String>): Boolean {
    if (packageName.isNullOrBlank() || certs.isEmpty()) return false
    return try {
        client.isTrustedApp(packageName, certs)
    } catch (_: DernException) {
        false
    }
}

/** This form with the page its app names, when the user trusts the app, signed with [certs], to name one. */
internal suspend fun LoginForm.asUserTrusts(client: DernClient, certs: List<String>): LoginForm =
    if (!trustedBrowser && userTrusts(client, packageName, certs)) believingPage() else this

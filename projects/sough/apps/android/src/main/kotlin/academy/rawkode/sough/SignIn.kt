package academy.rawkode.sough

import academy.rawkode.sough.core.SoughException

// Android keyboards can insert a space after a full stop. Never join
// separate words or rewrite a case-sensitive DID.
internal fun accountIdentifier(input: String): String? {
    val value = input.trim().removePrefix("@").trim()
    if (value.startsWith("did:")) {
        return value.takeIf { Regex("did:[a-z0-9]+:[^\\s]+").matches(it) }
    }
    val host = value.replace(Regex("[\\s\\p{Z}]*\\.[\\s\\p{Z}]*"), ".")
    val labels = host.split('.')
    val label = Regex("[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?")
    return host.takeIf {
        it.length <= 253 && labels.size >= 2 && labels.all(label::matches) &&
            labels.last().first().isLetter()
    }?.lowercase()
}

// Never put provider responses, OAuth callback URLs or grant details on screen.
internal fun accountFailure(error: Exception, signingIn: Boolean, browserRequested: Boolean, signedIn: Boolean): String {
    val reason = (error as? SoughException.Failed)?.reason.orEmpty().lowercase()
    return when {
        error is SoughException.SessionExpired -> "Your session expired. Sign in again to sync."
        signedIn && signingIn -> "Signed in, but the first sync failed. Tap Sync now to retry."
        !signingIn -> "Sync failed. Your local library is available. Try Sync now again later."
        "cancel" in reason -> "Sign-in cancelled."
        "timeout" in reason || "timed out" in reason -> "Sign-in timed out. Start again to request a new link."
        browserRequested -> "Couldn’t finish authorisation. Sign in again and approve access in the browser."
        "handle" in reason || "not found" in reason -> "Couldn’t verify this handle. Check the spelling or use your DID."
        else -> "Couldn’t start sign-in with your account provider. Check your handle and connection, then retry."
    }
}

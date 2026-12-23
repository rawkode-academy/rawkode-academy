package academy.rawkode.dern.data

import academy.rawkode.dern.PasskeyOperationException
import academy.rawkode.dern.core.DernException
import kotlinx.coroutines.CancellationException

/**
 * Why a repository call failed, with text that is safe to show the user.
 * Screens show [userMessage] and never a raw exception's message.
 */
sealed class DernFailure(val userMessage: String) : Exception(userMessage) {
    /**
     * Dern locked before or while the call ran. A result that may carry a
     * secret is dropped rather than returned after a lock.
     */
    class Locked : DernFailure(LOCKED_TEXT)

    /**
     * The stored sign-in session expired or was revoked. While unlocked the
     * app offers to sign in again (`reauthorize`); it does not lock.
     */
    class SessionExpired(userMessage: String) : DernFailure(userMessage)

    /** The request never reached the server: no connection, or the server is down. */
    class Unreachable : DernFailure(UNREACHABLE_TEXT)

    /** The operation failed; [userMessage] is Rust's message, capped in length. */
    class Failed(userMessage: String) : DernFailure(userMessage)

    /**
     * An import, a backup restore or a CXF import failed. Its parse errors
     * can quote the input, so the message is a fixed text plus, when Rust
     * named one, the number of the record that failed.
     */
    class ImportFailed(val recordNumber: Int?) : DernFailure(importText(recordNumber))

    companion object {
        /** The longest Rust message shown as is. */
        const val MAXIMUM_MESSAGE_LENGTH = 300

        internal const val LOCKED_TEXT = "Dern is locked."
        internal const val UNREACHABLE_TEXT = "Dern could not reach the server. Check your connection and try again."
        internal const val GENERIC_TEXT = "Something went wrong. Try again."
        internal const val IMPORT_TEXT =
            "The data could not be imported. Check the file, its format and its password."

        private fun importText(recordNumber: Int?): String =
            if (recordNumber == null) IMPORT_TEXT else "$IMPORT_TEXT (record $recordNumber)"
    }
}

/** How a call's errors are shown: as Rust words them, or redacted. */
enum class ErrorRedaction {
    /** Rust's message, capped in length. */
    None,

    /** A fixed text and the failing record number: the input never shows. */
    Import,
}

/** Rust's message for a call that needs an unlocked client while locked. */
private const val RUST_LOCKED_REASON = "Dern is locked"

/** How Rust's HTTP client words a request that got no answer; what follows is only an address. */
private const val UNREACHABLE = "error sending request"

private val recordNumberPattern =
    Regex("""\b(?:record|item|row|entry|line)\s*#?\s*(\d{1,9})\b""", RegexOption.IGNORE_CASE)

/**
 * Maps any failure of a call to a [DernFailure]. Cancellation is never
 * mapped: it is rethrown by the caller before this runs.
 */
internal fun Throwable.toFailure(redaction: ErrorRedaction): DernFailure {
    check(this !is CancellationException) { "cancellation is not a failure" }
    return when (this) {
        is DernFailure -> this
        is DernException.SessionExpired -> DernFailure.SessionExpired(capped(reason))
        is DernException.Failed -> when {
            reason == RUST_LOCKED_REASON -> DernFailure.Locked()
            redaction == ErrorRedaction.Import -> DernFailure.ImportFailed(recordNumber(reason))
            UNREACHABLE in reason && reason.startsWith("network error: ") ->
                DernFailure.Unreachable()
            else -> DernFailure.Failed(capped(reason))
        }
        is PasskeyOperationException -> DernFailure.Failed(capped(description))
        // UniFFI internal errors, JNA errors and anything else: their text is
        // not written for users and may carry arguments.
        else -> DernFailure.Failed(DernFailure.GENERIC_TEXT)
    }
}

/** A message on one line, at most [DernFailure.MAXIMUM_MESSAGE_LENGTH] characters. */
internal fun capped(message: String): String {
    val oneLine = message.replace(Regex("""\s+"""), " ").trim()
    if (oneLine.isEmpty()) return DernFailure.GENERIC_TEXT
    if (oneLine.length <= DernFailure.MAXIMUM_MESSAGE_LENGTH) return oneLine
    return oneLine.take(DernFailure.MAXIMUM_MESSAGE_LENGTH - 1).trimEnd() + "…"
}

/** The record number a Rust import error names, if any; never any other text. */
internal fun recordNumber(reason: String): Int? =
    recordNumberPattern.find(reason)?.groupValues?.get(1)?.toIntOrNull()

package academy.rawkode.dern.data

/**
 * Work the repository runs after a call succeeds, at the points the Flutter
 * dispatcher ran it, so no screen can forget it.
 */
enum class PostOperation {
    /** Drop the autofill login index: after every vault, item or passkey change, and after `vaults()`. */
    ClearLoginIndex,

    /** Start publishing the outbox: after a queued write. */
    ScheduleSync,

    /** Tell the app it unlocked: after unlock, set-up, pairing, recovery and an account switch. */
    Unlocked,

    /** Delete the Keystore-wrapped device key: when the keyring moves to a passphrase. */
    DeleteStoredDeviceKey,

    /** Delete the device key, then reset the app: after a purge that wiped this device. */
    AccountReset,
}

/**
 * What a repository call is: whether its result may carry a secret (and so
 * is dropped when a lock ran while it was in flight), which hooks run after
 * it succeeds, and how its errors are shown.
 */
class CallKind private constructor(
    val mayReturnSecrets: Boolean,
    val after: List<PostOperation>,
    val redaction: ErrorRedaction,
) {
    /** The same kind, with its errors redacted as an import's. */
    fun redactedAsImport(): CallKind = CallKind(mayReturnSecrets, after, ErrorRedaction.Import)

    companion object {
        /** Reads that return no secret. */
        val Read = CallKind(mayReturnSecrets = false, after = emptyList(), redaction = ErrorRedaction.None)

        /** Reads whose result may carry a secret. */
        val Secret = CallKind(mayReturnSecrets = true, after = emptyList(), redaction = ErrorRedaction.None)

        /** A call that changes state and returns no secret, followed by [after]. */
        fun change(vararg after: PostOperation): CallKind =
            CallKind(mayReturnSecrets = false, after = after.toList(), redaction = ErrorRedaction.None)

        /** A call that changes state and returns a secret, followed by [after]. */
        fun secretChange(vararg after: PostOperation): CallKind =
            CallKind(mayReturnSecrets = true, after = after.toList(), redaction = ErrorRedaction.None)
    }
}

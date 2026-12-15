package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred

/**
 * An unlock source that opens only with [passphrase] (or the device key
 * when [deviceKeyOpens]) and otherwise fails with [failure], as Rust does.
 * It records what each unlock received, and wipes the passphrase as
 * `ProtectionProvider` does.
 */
class FakeUnlockSource(
    var method: UnlockMethod = UnlockMethod.PASSPHRASE,
    private val passphrase: String = "correct horse",
    var deviceKeyOpens: Boolean = true,
    var failure: DernFailure = DernFailure.Failed(WRONG_PASSPHRASE_TEXT),
) : UnlockSource {
    /** Each unlock's method and the passphrase it carried (`null` for the device key). */
    val unlocks = mutableListOf<Pair<UnlockMethod, String?>>()

    /** The passphrases handed in, to check they were wiped. */
    val inputs = mutableListOf<SecretInput>()

    /** When set, the next unlock waits for it. */
    var gate: CompletableDeferred<Unit>? = null

    /** When set, reading the unlock method fails with it. */
    var methodFailure: DernFailure? = null

    override suspend fun unlockMethod(): UnlockMethod {
        methodFailure?.let { throw it }
        return method
    }

    override suspend fun unlock(method: UnlockMethod, passphrase: SecretInput?) {
        passphrase?.let { inputs += it }
        val typed = passphrase?.use { String(it) }
        unlocks += method to typed
        gate?.let { gate = null; it.await() }
        val opens = when (method) {
            UnlockMethod.PASSPHRASE -> typed == this.passphrase
            UnlockMethod.DEVICE_KEY -> deviceKeyOpens
        }
        if (!opens) throw failure
    }

    companion object {
        /** Rust's message for a wrong passphrase. */
        const val WRONG_PASSPHRASE_TEXT = "wrong passphrase or corrupted keyring"

        /** Rust's message while its wrong-secret backoff makes the user wait. */
        const val BACKOFF_TEXT = "too many wrong attempts; try again in 30 seconds"
    }
}

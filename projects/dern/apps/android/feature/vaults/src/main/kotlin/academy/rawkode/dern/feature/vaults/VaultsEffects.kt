package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.StateFlow

/** A one-shot outcome a vaults screen shows or acts on. */
sealed interface VaultsEffect {
    /** A short confirmation, for the snackbar. Never carries a secret. */
    data class Message(val text: String) : VaultsEffect

    /** A call failed; the snackbar shows its user-safe text. */
    data class Failure(val failure: DernFailure) : VaultsEffect

    /** A vault was created or joined: show its items. */
    data class ShowVault(val reference: String) : VaultsEffect
}

/**
 * Runs [block] and reports how it went, unless a lock happened meanwhile:
 * then nothing it produced is used. [DernFailure] goes to [onFailure];
 * anything else is a bug and is rethrown.
 */
internal suspend fun <T> guarded(
    lockEpoch: StateFlow<Long>,
    onFailure: (DernFailure) -> Unit,
    block: suspend () -> T,
): Result<T>? {
    val epoch = lockEpoch.value
    val result = try {
        Result.success(block())
    } catch (e: CancellationException) {
        throw e
    } catch (e: DernFailure) {
        Result.failure(e)
    }
    if (lockEpoch.value != epoch) return null
    result.exceptionOrNull()?.let { onFailure(it as DernFailure) }
    return result
}

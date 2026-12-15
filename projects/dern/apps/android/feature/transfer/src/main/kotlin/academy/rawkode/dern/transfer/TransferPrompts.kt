package academy.rawkode.dern.transfer

import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** A dialog an export is waiting on. */
sealed interface TransferPrompt {
    /** Asks for proof that the user is present before [scope]'s export. */
    data class Reauthenticate(val scope: ReauthenticationScope, val passphraseRequired: Boolean) : TransferPrompt
}

/** The user closed a prompt: the export stops and its document is deleted. */
internal class PromptDismissed : Exception("The export was cancelled.")

/**
 * The one dialog an export may be waiting on at a time. An export suspends
 * in [reauthenticate] until the screen answers with [answer] or [dismiss];
 * a lock dismisses it ([dismiss]), so an export never waits past a lock.
 */
internal class TransferPrompts {
    private val prompt = MutableStateFlow<TransferPrompt?>(null)
    private var pending: CompletableDeferred<SecretInput?>? = null

    /** The dialog to show, if any. */
    val current: StateFlow<TransferPrompt?> = prompt.asStateFlow()

    /**
     * Shows the re-authentication dialog and returns the typed passphrase,
     * or `null` for a device-key user. Throws [PromptDismissed] when the
     * user cancelled or Dern locked.
     */
    @OptIn(ExperimentalCoroutinesApi::class)
    suspend fun reauthenticate(scope: ReauthenticationScope, passphraseRequired: Boolean): SecretInput? {
        dismiss()
        val answer = CompletableDeferred<SecretInput?>()
        pending = answer
        prompt.value = TransferPrompt.Reauthenticate(scope, passphraseRequired)
        try {
            return answer.await()
        } catch (e: Throwable) {
            // Cancelled after the user answered: nobody takes the passphrase.
            if (answer.isCompleted && !answer.isCancelled) {
                runCatching { answer.getCompleted()?.wipe() }
            }
            throw e
        } finally {
            if (pending === answer) {
                pending = null
                prompt.value = null
            }
        }
    }

    /** The user confirmed the dialog; a passphrase nobody waits for is wiped. */
    fun answer(passphrase: SecretInput?) {
        val waiting = pending
        if (waiting == null || !waiting.complete(passphrase)) passphrase?.wipe()
    }

    /** The user closed the dialog, or Dern locked. */
    fun dismiss() {
        pending?.completeExceptionally(PromptDismissed())
        pending = null
        prompt.value = null
    }
}

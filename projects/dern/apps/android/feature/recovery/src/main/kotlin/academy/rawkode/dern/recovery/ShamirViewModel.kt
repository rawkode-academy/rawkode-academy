package academy.rawkode.dern.recovery

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.qr.QrMatrix
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The fewest shares a split has and needs (Rust's limit; Rust checks it again). */
const val MINIMUM_SHARES = 2

/** The most shares a split has (Rust's limit; Rust checks it again). */
const val MAXIMUM_SHARES = 16

/** The QR code of one share, open in its dialog. */
class ShareQr(val index: Int, val matrix: QrMatrix) {
    override fun toString(): String = "ShareQr($index)"
}

/**
 * The recovery shares screen. [split] and [recovered] carry secrets: they
 * live only in this state, which the session's ViewModel store drops on
 * lock, and the screen shows them masked until revealed.
 */
data class ShamirUiState(
    val threshold: Int = MINIMUM_SHARES,
    val total: Int = 3,
    val busy: Boolean = false,
    val split: SplitShares? = null,
    val recovered: RecoveredSecret? = null,
    val qr: ShareQr? = null,
    val error: String? = null,
    val notice: String? = null,
)

/**
 * Splits a secret into shares and recovers one from shares, all in Rust.
 * It lives in the unlocked session's store, so a lock clears it.
 */
class ShamirViewModel(
    private val shares: RecoveryShares,
    private val clipboard: SensitiveClipboard,
) : ViewModel() {
    private val mutableState = MutableStateFlow(ShamirUiState())

    /** What the screen shows. */
    val state: StateFlow<ShamirUiState> = mutableState.asStateFlow()

    /** Sets how many shares recover the secret; the total grows to match. */
    fun setThreshold(threshold: Int) = mutableState.update {
        val clamped = threshold.coerceIn(MINIMUM_SHARES, MAXIMUM_SHARES)
        it.copy(threshold = clamped, total = maxOf(it.total, clamped))
    }

    /** Sets how many shares to issue; the threshold shrinks to match. */
    fun setTotal(total: Int) = mutableState.update {
        val clamped = total.coerceIn(MINIMUM_SHARES, MAXIMUM_SHARES)
        it.copy(total = clamped, threshold = minOf(it.threshold, clamped))
    }

    /** Splits [secret], which is wiped whatever happens. */
    fun split(secret: SecretInput) {
        if (secret.isEmpty) {
            secret.wipe()
            mutableState.update { it.copy(error = EMPTY_SECRET_TEXT) }
            return
        }
        val (threshold, total) = mutableState.value.let { it.threshold to it.total }
        runExclusive(onFailure = { secret.wipe() }) {
            val split = try {
                shares.split(secret, threshold, total)
            } finally {
                secret.wipe()
            }
            mutableState.update { it.copy(split = split, qr = null) }
        }
    }

    /** Recovers the secret from [pasted] shares, which are wiped whatever happens. */
    fun recover(pasted: SecretInput) {
        if (pasted.isEmpty) {
            pasted.wipe()
            mutableState.update { it.copy(error = NO_SHARES_TEXT) }
            return
        }
        runExclusive(onFailure = { pasted.wipe() }) {
            val recovered = try {
                shares.recover(pasted)
            } finally {
                pasted.wipe()
            }
            mutableState.update { it.copy(recovered = recovered) }
        }
    }

    /** Copies share [index] of the split as a secret. */
    fun copyShare(index: Int) {
        val share = mutableState.value.split?.shares?.firstOrNull { it.index == index } ?: return
        launch {
            clipboard.copyRecoverySecret(share.encoded)
            mutableState.update { it.copy(notice = "Share $index copied") }
        }
    }

    /** Copies the recovered secret as a secret. */
    fun copyRecoveredSecret() {
        val recovered = mutableState.value.recovered ?: return
        launch {
            clipboard.copyRecoverySecret(recovered.secret)
            mutableState.update { it.copy(notice = "Secret copied") }
        }
    }

    /** Opens the QR code of share [index]. */
    fun showQr(index: Int) {
        val share = mutableState.value.split?.shares?.firstOrNull { it.index == index } ?: return
        launch {
            val matrix = shares.qrMatrix(share.encoded)
            mutableState.update { it.copy(qr = ShareQr(index, matrix)) }
        }
    }

    /** Closes the QR dialog. */
    fun closeQr() = mutableState.update { it.copy(qr = null) }

    /** Forgets the shares of the split. */
    fun clearSplit() = mutableState.update { it.copy(split = null, qr = null) }

    /** Forgets the recovered secret. */
    fun clearRecovered() = mutableState.update { it.copy(recovered = null) }

    /** The screen showed [ShamirUiState.notice]. */
    fun noticeShown() = mutableState.update { it.copy(notice = null) }

    /** The screen showed [ShamirUiState.error]; it goes with the next action. */
    fun dismissError() = mutableState.update { it.copy(error = null) }

    override fun onCleared() {
        // The session ended (a lock, an account switch) or the route was
        // popped: drop every share and recovered secret now.
        mutableState.value = ShamirUiState()
    }

    /** Runs a step that may fail without the busy flag: a copy or a QR code. */
    private fun launch(block: suspend () -> Unit) {
        viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (failure: DernFailure) {
                mutableState.update { it.copy(error = failure.userMessage) }
            }
        }
    }

    /** Runs a split or a recovery, one at a time, showing its failure. */
    private fun runExclusive(onFailure: () -> Unit, block: suspend () -> Unit) {
        if (mutableState.value.busy) {
            onFailure()
            return
        }
        mutableState.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (failure: DernFailure) {
                mutableState.update { it.copy(error = failure.userMessage) }
            } finally {
                mutableState.update { it.copy(busy = false) }
            }
        }
    }

    companion object {
        /** Shown when Split is pressed with no secret typed. */
        const val EMPTY_SECRET_TEXT = "Type the secret to split."

        /** Shown when Recover is pressed with no shares pasted. */
        const val NO_SHARES_TEXT = "Paste the shares, one per line."
    }
}

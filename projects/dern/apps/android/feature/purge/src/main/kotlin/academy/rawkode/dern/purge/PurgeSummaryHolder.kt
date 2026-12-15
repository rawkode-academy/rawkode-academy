package academy.rawkode.dern.purge

import academy.rawkode.dern.core.PdsPurgeSummary
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * What a purge deleted, as the summary after the reset shows it: counts
 * only. It holds no secret, no DID and no space reference, so it may
 * outlive the session and the account it describes.
 */
data class PurgeSummary(
    val publicRecords: Int,
    val spaceRecords: Int,
    val vaultSpaces: Int,
    val pairingSpaces: Int,
    val sharedSpacesKept: Int,
) {
    companion object {
        /** The counts of Rust's [summary]; everything else in it is dropped. */
        fun of(summary: PdsPurgeSummary) = PurgeSummary(
            publicRecords = summary.publicRecordCount.toInt(),
            spaceRecords = summary.spaceRecordCount.toInt(),
            vaultSpaces = summary.ownedVaultSpaces.size,
            pairingSpaces = summary.pairingSpaces.size,
            sharedSpacesKept = summary.sharedVaultSpaces.size,
        )
    }
}

/**
 * Where the purge sheet runs what must outlive it, and where the summary
 * goes. The purge locks and resets the app while it runs, which clears the
 * session store and the sheet with it; cancelling the call then would cut
 * the Rust purge short.
 */
interface PurgeRunner {
    /** Runs [block] to completion in a scope that neither the reset nor the sheet closing ends. */
    fun launch(block: suspend () -> Unit)

    /** Shows [summary] above whatever the root shows next, until dismissed. */
    fun publish(summary: PurgeSummary)
}

/**
 * The purge summary across the reset (§6.6 of the Android design): a
 * `ViewModel` of the main activity, outside the session store, so neither
 * the lock the purge causes nor the end of the session clears it. The
 * overlay shows [summary] above the onboarding graph until the user
 * dismisses it. It is also the [PurgeRunner]: the purge runs in its scope.
 */
class PurgeSummaryHolder : ViewModel(), PurgeRunner {
    private val mutableSummary = MutableStateFlow<PurgeSummary?>(null)

    /** The last purge's summary, until dismissed. */
    val summary: StateFlow<PurgeSummary?> = mutableSummary.asStateFlow()

    override fun publish(summary: PurgeSummary) {
        mutableSummary.value = summary
    }

    /** The user read the summary. */
    fun dismiss() {
        mutableSummary.value = null
    }

    override fun launch(block: suspend () -> Unit) {
        viewModelScope.launch { block() }
    }
}

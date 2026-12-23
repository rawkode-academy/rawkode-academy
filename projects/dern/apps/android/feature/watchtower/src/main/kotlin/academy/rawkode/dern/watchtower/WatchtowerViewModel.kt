package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.WatchtowerAudits
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * What the Watchtower screen shows.
 *
 * @property breachCheckEnabled the sealed breach-check choice, as Rust last
 *   said; `null` until it was read.
 * @property includeArchived whether the next audit includes archived items.
 * @property running an audit, a dismissal or a breach-check change is in flight.
 * @property report the last audit, or `null` before the first one.
 * @property showDismissed the dismissed findings are shown instead of the active ones.
 * @property error the last failure's user-safe text.
 */
data class WatchtowerUiState(
    val breachCheckEnabled: Boolean? = null,
    val includeArchived: Boolean = false,
    val running: Boolean = false,
    val report: WatchtowerReportInfo? = null,
    val showDismissed: Boolean = false,
    val error: String? = null,
) {
    /** The findings the list shows, by remedy: the dismissed ones, or the active ones. */
    val shownGroups: List<FindingGroup> by lazy {
        groupFindings(if (showDismissed) report?.dismissedFindings.orEmpty() else report?.findings.orEmpty())
    }
}

/** What the Watchtower screen asks for. */
sealed interface WatchtowerEvent {
    /** Run the audit with the current options. */
    data object Run : WatchtowerEvent

    /** Turn the online breach check on or off; Rust seals the choice on this device. */
    data class SetBreachCheck(val enabled: Boolean) : WatchtowerEvent

    /** Include archived items in the next audit, or not. */
    data class SetIncludeArchived(val include: Boolean) : WatchtowerEvent

    /** Show the dismissed findings, or the active ones. */
    data class ShowDismissed(val show: Boolean) : WatchtowerEvent

    /** Dismiss ([dismiss]) or restore a finding, then run the audit again. */
    data class Dismiss(val dismissalId: String, val dismiss: Boolean) : WatchtowerEvent

    /** The error was shown. */
    data object ErrorShown : WatchtowerEvent
}

/**
 * The Watchtower screen's state over [WatchtowerAudits].
 *
 * The breach-check choice is Rust's: read on creation, changed only
 * through Rust, which seals it in the keyring per device and keeps it off
 * until the user turns it on (design D2). The audit itself never takes a
 * breach-check flag from here.
 *
 * The report names items and vaults, so the first move of [LockController.lockEpoch]
 * drops it and cancels the work in flight, independently of the session
 * store being cleared.
 */
class WatchtowerViewModel(
    private val audits: WatchtowerAudits,
    lock: LockController,
) : ViewModel() {
    private val mutableState = MutableStateFlow(WatchtowerUiState())

    /** What the screen shows. */
    val state: StateFlow<WatchtowerUiState> = mutableState.asStateFlow()

    private var work: Job? = null
    private var locked = false

    init {
        viewModelScope.launch {
            lock.lockEpoch.drop(1).collect { onLocked() }
        }
        perform { refreshBreachCheck() }
    }

    /** Handles [event]. */
    fun onEvent(event: WatchtowerEvent) {
        if (locked) return
        when (event) {
            WatchtowerEvent.Run -> perform { audit() }
            is WatchtowerEvent.SetBreachCheck -> perform {
                audits.setWatchtowerBreachCheckEnabled(event.enabled)
                refreshBreachCheck()
            }
            is WatchtowerEvent.SetIncludeArchived -> mutableState.update { it.copy(includeArchived = event.include) }
            is WatchtowerEvent.ShowDismissed -> mutableState.update { it.copy(showDismissed = event.show) }
            is WatchtowerEvent.Dismiss -> perform {
                audits.dismissWatchtowerAlert(event.dismissalId, event.dismiss)
                audit()
            }
            WatchtowerEvent.ErrorShown -> mutableState.update { it.copy(error = null) }
        }
    }

    private suspend fun refreshBreachCheck() {
        val enabled = audits.watchtowerBreachCheckEnabled()
        mutableState.update { it.copy(breachCheckEnabled = enabled) }
    }

    private suspend fun audit() {
        val report = audits.runWatchtower(includeArchived = mutableState.value.includeArchived)
        mutableState.update { it.copy(report = report) }
    }

    /** Runs [block] unless other work is in flight, showing progress and a failure's user-safe text. */
    private fun perform(block: suspend () -> Unit) {
        if (work?.isActive == true) return
        mutableState.update { it.copy(running = true, error = null) }
        work = viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                if (!locked) mutableState.update { it.copy(error = e.userMessage) }
            } finally {
                if (!locked) mutableState.update { it.copy(running = false) }
            }
        }
    }

    private fun onLocked() {
        locked = true
        work?.cancel()
        mutableState.value = WatchtowerUiState()
    }

    override fun onCleared() {
        mutableState.value = WatchtowerUiState()
    }

    companion object {
        /** The factory the screen creates this with, in the route's session-scoped store. */
        fun factory(audits: WatchtowerAudits, lock: LockController): ViewModelProvider.Factory = viewModelFactory {
            initializer { WatchtowerViewModel(audits, lock) }
        }
    }
}

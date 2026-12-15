package academy.rawkode.dern.root

import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.padding
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Text of the app bar's sync actions. */
object ShellSyncTexts {
    const val REFRESH = "Refresh vaults"

    /** The Sync button's label while [count] writes wait in the outbox. */
    fun syncLabel(count: Int) = "Sync $count"

    /** The Sync button's description for [count] waiting writes. */
    fun syncDescription(count: Int) = "Sync $count local ${if (count == 1) "change" else "changes"}"

    /** What a finished "Sync" reports. Counts only. */
    fun synced(summary: OutboxFlushSummary): String {
        val parts = buildList {
            add("Synced ${summary.syncedCount} ${plural(summary.syncedCount, "change")}")
            if (summary.conflictCount > 0u) add("${summary.conflictCount} ${plural(summary.conflictCount, "conflict")}")
            if (summary.deferredCount > 0u) add("${summary.deferredCount} waiting for the network")
        }
        return parts.joinToString(", ")
    }

    private fun plural(count: UInt, noun: String) = if (count == 1u) noun else "${noun}s"
}

/**
 * What the app bar's "Sync N" and Refresh need: the outbox count, its
 * publication and the vaults' verification. Counts only, never an item.
 */
interface ShellSyncSource {
    /** The lock signal: the count is dropped and late answers ignored once it moves. */
    val lockEpoch: StateFlow<Long>

    /** Emits whenever the count may have changed (a queued write, a background sync, a refresh). */
    val outboxChanges: Flow<Unit>

    /** How many writes wait in the outbox, across every vault. */
    suspend fun pendingWriteCount(): Int

    /** Publishes the whole outbox now. */
    suspend fun flushOutbox(): OutboxFlushSummary

    /** Verifies the vaults against the PDS again; open vault screens get the result. */
    suspend fun verifyVaults()
}

/** [ShellSyncSource] over the repository. */
class RepositoryShellSync(
    private val repository: DernRepository,
    override val lockEpoch: StateFlow<Long>,
) : ShellSyncSource {
    override val outboxChanges: Flow<Unit>
        get() = repository.outboxChanges

    override suspend fun pendingWriteCount(): Int = repository.pendingWrites(null).size

    override suspend fun flushOutbox(): OutboxFlushSummary = repository.flushOutbox(null)

    override suspend fun verifyVaults() {
        repository.vaults()
    }
}

/** What the app bar's sync actions show: the writes waiting and whether a sync runs. */
data class ShellSyncUiState(val pendingWrites: Int = 0, val busy: Boolean = false)

/**
 * The app bar's "Sync N" and Refresh, on every tab, as Flutter's app bar
 * had them. Session-scoped: the session store clears it on every lock, and
 * it also drops its count on the first lock epoch change and ignores any
 * answer that arrives after it.
 */
class ShellSyncViewModel(private val source: ShellSyncSource) : ViewModel() {
    private val openedEpoch = source.lockEpoch.value
    private val mutableState = MutableStateFlow(ShellSyncUiState())
    private val messages = Channel<String>(Channel.BUFFERED)
    private var operation: Job? = null

    /** What the app bar shows. */
    val state: StateFlow<ShellSyncUiState> = mutableState.asStateFlow()

    /** Counts-only notices for the shell's snackbar, each delivered once. */
    val notices: Flow<String> = messages.receiveAsFlow()

    private val locked: Boolean
        get() = source.lockEpoch.value != openedEpoch

    init {
        viewModelScope.launch {
            source.lockEpoch.collect { if (it != openedEpoch) dropEverything() }
        }
        viewModelScope.launch { source.outboxChanges.collect { recount() } }
        recountSoon()
    }

    /** Reads the count again: the tab or screen changed, or the app came back. */
    fun recountSoon() {
        if (!locked) viewModelScope.launch { recount() }
    }

    /** "Sync N": publishes the outbox, then verifies the vaults, then counts again. */
    fun syncNow() = launchSync {
        val summary = attempt { source.flushOutbox() }
        if (summary != null && !locked) messages.trySend(ShellSyncTexts.synced(summary))
        attempt { source.verifyVaults() }
    }

    /** Refresh: verifies the vaults against the PDS again, then counts again. */
    fun refresh() = launchSync { attempt { source.verifyVaults() } }

    private fun launchSync(block: suspend () -> Unit) {
        if (locked || mutableState.value.busy) return
        mutableState.update { it.copy(busy = true) }
        operation = viewModelScope.launch {
            try {
                block()
                recount()
            } finally {
                if (!locked) mutableState.update { it.copy(busy = false) }
            }
        }
    }

    private suspend fun recount() {
        val count = attempt(report = false) { source.pendingWriteCount() } ?: return
        if (!locked) mutableState.update { it.copy(pendingWrites = count) }
    }

    /** Runs [block]; a failure becomes a notice (an expired sign-in also shows the shell's banner). */
    private suspend fun <T> attempt(report: Boolean = true, block: suspend () -> T): T? = try {
        block().takeUnless { locked }
    } catch (e: CancellationException) {
        throw e
    } catch (e: DernFailure) {
        if (report && !locked && e !is DernFailure.Locked) messages.trySend(e.userMessage)
        null
    }

    private fun dropEverything() {
        operation?.cancel()
        mutableState.value = ShellSyncUiState()
    }

    companion object {
        /** Builds the app bar's sync ViewModel over [source]. */
        fun factory(source: ShellSyncSource): ViewModelProvider.Factory = viewModelFactory {
            initializer { ShellSyncViewModel(source) }
        }
    }
}

/**
 * The app bar's "Sync N", shown while writes wait in the outbox, and
 * Refresh. Both are disabled while one runs.
 */
@Composable
internal fun ShellSyncActions(viewModel: ShellSyncViewModel) {
    val state by viewModel.state.collectAsState()
    if (state.pendingWrites > 0) {
        val description = ShellSyncTexts.syncDescription(state.pendingWrites)
        TextButton(
            onClick = viewModel::syncNow,
            enabled = !state.busy,
            modifier = Modifier.semantics { contentDescription = description },
        ) {
            BadgedBox(badge = { Badge { Text(state.pendingWrites.toString()) } }) {
                Text(ShellSyncTexts.syncLabel(state.pendingWrites), modifier = Modifier.padding(end = 8.dp))
            }
        }
    }
    IconButton(onClick = viewModel::refresh, enabled = !state.busy) {
        Icon(Icons.Filled.Refresh, contentDescription = ShellSyncTexts.REFRESH)
    }
}

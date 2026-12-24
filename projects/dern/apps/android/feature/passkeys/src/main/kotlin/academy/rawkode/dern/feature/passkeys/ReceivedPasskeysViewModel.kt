package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceOutcome
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.ReceivedPasskeyStatus
import academy.rawkode.dern.data.DernFailure
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Passkeys the other app kept together.
 *
 * @property name the other app's vault or folder, or `null` when it named none.
 */
data class ReceivedGroup(val name: String?, val passkeys: List<ReceivedPasskey>)

/**
 * What the screen for received passkeys shows. It holds sites and user
 * names, never a key.
 *
 * @property passkeys every passkey that still waits.
 * @property choices the vault chosen for each passkey, by its id; one that
 *   isn't there is not saved.
 * @property problems why the last save left a passkey out, by its id.
 * @property saved how many were saved since the screen opened.
 */
data class ReceivedPasskeysUiState(
    val loading: Boolean = true,
    val passkeys: List<ReceivedPasskey> = emptyList(),
    val vaults: List<VaultChoice> = emptyList(),
    val choices: Map<UInt, String> = emptyMap(),
    val problems: Map<UInt, PasskeyChoiceOutcome> = emptyMap(),
    val saved: Int = 0,
    val busy: Boolean = false,
    val error: String? = null,
    val confirmingForget: Boolean = false,
) {
    /** The passkeys Dern can save, as the other app grouped them, in its order. */
    val groups: List<ReceivedGroup> = passkeys
        .filter { it.status == ReceivedPasskeyStatus.NEW }
        .groupBy { passkey ->
            // The account only tells vaults apart when there are several.
            val account = passkey.account.takeIf { passkeys.distinctBy(ReceivedPasskey::account).size > 1 }
            (passkey.collections + listOfNotNull(account)).filter(String::isNotEmpty).joinToString(", ").ifEmpty { null }
        }
        .map { (name, members) -> ReceivedGroup(name, members) }

    /** The passkeys Dern already has. */
    val stored: List<ReceivedPasskey> = passkeys.filter { it.status == ReceivedPasskeyStatus.STORED }

    /** The passkeys Dern can't take. */
    val unusable: List<ReceivedPasskey> =
        passkeys.filter { it.status != ReceivedPasskeyStatus.NEW && it.status != ReceivedPasskeyStatus.STORED }

    /** How many a save would write. */
    val chosen: Int = groups.sumOf { group -> group.passkeys.count { it.id in choices } }

    /** How many are in the other app only, and would stay so if the user finished now. */
    val leftBehind: Int = groups.sumOf { it.passkeys.size } + unusable.size
}

/**
 * Sorting received passkeys into vaults. A session ViewModel, cleared on
 * every lock; the passkeys themselves wait in Rust, so a lock here loses
 * only the choices.
 *
 * Nothing is saved until [save], and a passkey with no vault chosen is never
 * saved. A group starts with the vault of the same name when there is one,
 * or the only vault.
 */
class ReceivedPasskeysViewModel(
    private val transfers: PasskeyTransfers,
    private val service: PasskeysService,
) : ViewModel() {
    private val mutableState = MutableStateFlow(ReceivedPasskeysUiState())

    /** The screen's state. */
    val state: StateFlow<ReceivedPasskeysUiState> = mutableState.asStateFlow()

    init {
        load()
    }

    /** Reads the passkeys and the vaults, again after a failure. */
    fun load() {
        viewModelScope.launch {
            mutableState.update { it.copy(loading = true, error = null) }
            val error = attempt {
                val vaults = service.writableVaults().map { VaultChoice(it.reference, it.name) }
                val passkeys = if (transfers.refresh()) transfers.received() else emptyList()
                mutableState.update { it.copy(passkeys = passkeys, vaults = vaults) }
                mutableState.update { it.copy(choices = suggestions(it)) }
            }
            mutableState.update { it.copy(loading = false, error = error) }
        }
    }

    /** Chooses [vault] for every passkey of [group]; `null` leaves them out. */
    fun chooseForGroup(group: ReceivedGroup, vault: String?) = choose(group.passkeys.map { it.id }, vault)

    /** Chooses [vault] for one passkey; `null` leaves it out. */
    fun chooseForPasskey(passkey: ReceivedPasskey, vault: String?) = choose(listOf(passkey.id), vault)

    private fun choose(ids: List<UInt>, vault: String?) = mutableState.update { current ->
        if (current.busy) return@update current
        val choices = if (vault == null) current.choices - ids.toSet() else current.choices + ids.associateWith { vault }
        current.copy(choices = choices)
    }

    /** Saves every passkey that has a vault, then shows what still waits and why. */
    fun save() {
        val current = mutableState.value
        val choices = current.groups.flatMap { it.passkeys }
            .mapNotNull { passkey -> current.choices[passkey.id]?.let { PasskeyChoice(passkey.id, it) } }
        if (current.busy || choices.isEmpty()) return
        mutableState.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val error = attempt {
                val results = transfers.save(choices)
                val saved = results.count { it.outcome == PasskeyChoiceOutcome.SAVED }
                val problems = results
                    .filter { it.outcome != PasskeyChoiceOutcome.SAVED && it.outcome != PasskeyChoiceOutcome.ALREADY_STORED }
                    .associate { it.id to it.outcome }
                val done = results.map { it.id }.toSet() - problems.keys
                // First from what is known, in case reading them again fails.
                mutableState.update { state ->
                    state.copy(
                        saved = state.saved + saved,
                        problems = problems,
                        passkeys = state.passkeys.filter { it.id !in done },
                    )
                }
                if (transfers.state.value is PasskeyTransferState.Waiting) {
                    val waiting = transfers.received()
                    mutableState.update { it.copy(passkeys = waiting) }
                }
            }
            mutableState.update { it.copy(busy = false, error = error) }
        }
    }

    /**
     * The user is done. Passkeys that are only in the other app are named
     * first; otherwise what waits is forgotten and [onClosed] runs.
     */
    fun finish(onClosed: () -> Unit) {
        val current = mutableState.value
        if (current.busy) return
        if (current.leftBehind > 0) {
            mutableState.update { it.copy(confirmingForget = true) }
        } else {
            forget(onClosed)
        }
    }

    /** Keeps what waits. */
    fun cancelForget() = mutableState.update { it.copy(confirmingForget = false) }

    /** Forgets what waits, then runs [onClosed]. */
    fun forget(onClosed: () -> Unit) {
        mutableState.update { it.copy(confirmingForget = false, busy = true) }
        viewModelScope.launch {
            val error = attempt { transfers.forget() }
            mutableState.update { it.copy(busy = false, error = error) }
            if (error == null) onClosed()
        }
    }

    private suspend fun attempt(block: suspend () -> Unit): String? = try {
        block()
        null
    } catch (e: CancellationException) {
        throw e
    } catch (e: DernFailure) {
        e.userMessage
    }

    private companion object {
        /** The user's choices, and for the others the vault that is named like the group, or the only one. */
        fun suggestions(state: ReceivedPasskeysUiState): Map<UInt, String> {
            val suggested = state.groups.flatMap { it.passkeys }.mapNotNull { passkey ->
                val names = passkey.collections.map { it.substringAfterLast(" / ") }
                val vault = state.vaults.singleOrNull()
                    ?: state.vaults.filter { vault -> names.any { it.equals(vault.name, ignoreCase = true) } }.singleOrNull()
                vault?.let { passkey.id to it.reference }
            }
            return suggested.toMap() + state.choices
        }
    }
}

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.edited
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The list the wide layout shows beside the home list: one vault's items, or every vault's (`null`). */
data class ListSelection(val vault: String?)

/** The vault dialog that is open. */
sealed interface VaultDialog {
    /** Create vault: a name and the "Personal only" switch. */
    data class CreateVault(val busy: Boolean = false) : VaultDialog

    /**
     * Join shared vault. First the reference; once [owner] is known, its
     * DID and fingerprint to compare out of band before joining.
     */
    data class JoinVault(
        val reference: String = "",
        val owner: AccountCheck? = null,
        val busy: Boolean = false,
        val code: OwnerCode? = null,
    ) : VaultDialog
}

/** Confirming a vault's owner by comparing a six-digit code, in place of the fingerprint. */
sealed interface OwnerCode {
    /** The user proves who they are first: a passphrase field when [passphraseRequired], else a device prompt. */
    data class Reauthenticate(val passphraseRequired: Boolean) : OwnerCode

    /** The exchange runs, waiting for the owner to start theirs, naming this account. */
    data object Running : OwnerCode

    /** The code to compare with the one the owner sees; [approval] takes the answer. */
    data class Compare(val approval: PendingApproval) : OwnerCode
}

/**
 * The vaults home.
 *
 * @property vaults the vaults, cached first, then verified.
 * @property loaded a vault list arrived, cached or verified.
 * @property verified the list was verified against the PDS.
 * @property query the quick search's text.
 * @property hits the items matching [query], filtered in memory.
 * @property favourites the pinned favourites.
 * @property activeItemCount the live items across every vault.
 * @property contactCard the contact card, when there is one.
 * @property contactCardLinkedName the system contact it is linked to.
 * @property pendingWrites writes waiting in the outbox.
 * @property busy a contact card sync is running.
 * @property selection what the wide layout's list pane shows.
 * @property dialog the open vault dialog.
 */
data class VaultsHomeUiState(
    val vaults: List<VaultSummary> = emptyList(),
    val loaded: Boolean = false,
    val verified: Boolean = false,
    val query: String = "",
    val hits: List<SearchItemSummary> = emptyList(),
    val favourites: List<SearchItemSummary> = emptyList(),
    val activeItemCount: Int = 0,
    val contactCard: SearchItemSummary? = null,
    val contactCardLinkedName: String? = null,
    val pendingWrites: Int = 0,
    val busy: Boolean = false,
    val selection: ListSelection? = null,
    val dialog: VaultDialog? = null,
)

/**
 * The vaults home: local-first vaults, the in-memory search, favourites,
 * the contact card, the outbox count, and the create and join vault flows.
 *
 * Session-scoped: the session store clears it on every lock. It also
 * watches the lock epoch itself and drops the vaults and the search index
 * on the first change, and any answer that arrives after a lock is thrown
 * away, so nothing it read outlives a lock.
 */
class VaultsHomeViewModel(
    private val dependencies: VaultsDependencies,
    private val now: () -> Long = System::currentTimeMillis,
) : ViewModel() {
    private val source = dependencies.source
    private val lockEpoch = dependencies.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(VaultsHomeUiState())
    private val effects = Channel<VaultsEffect>(Channel.BUFFERED)

    /** Every item's name, type, tags, URLs and user name, read once per change; never a secret value. */
    private var index: List<SearchItemSummary> = emptyList()
    private var locked = false
    private var shown = false
    private var observing: Job? = null
    private var codeExchange: Job? = null

    /** What the screen shows. */
    val state: StateFlow<VaultsHomeUiState> = mutableState.asStateFlow()

    /** Messages, failures and navigation, each delivered once. */
    val effect: Flow<VaultsEffect> = effects.receiveAsFlow()

    /** The number of items in the search index; zero after a lock. */
    val indexedItemCount: Int
        get() = index.size

    init {
        viewModelScope.launch {
            lockEpoch.collect { epoch -> if (epoch != openedEpoch) dropEverything() }
        }
        observing = viewModelScope.launch { observe() }
    }

    /** The screen is shown again (back from an item): re-read what may have changed. */
    fun onShown() {
        if (!shown) {
            shown = true
            return
        }
        launchGuarded { reloadDerived() }
    }

    /** Filters the search index; never calls Rust. */
    fun onQueryChange(query: String) {
        if (locked) return
        mutableState.update { it.copy(query = query, hits = ItemSearch.filter(index, query)) }
    }

    /** Shows [selection] in the wide layout's list pane. */
    fun select(selection: ListSelection?) {
        if (!locked) mutableState.update { it.copy(selection = selection) }
    }

    /** Opens the create vault dialog. */
    fun openCreateVault() {
        if (!locked) mutableState.update { it.copy(dialog = VaultDialog.CreateVault()) }
    }

    /** Opens the join vault dialog. */
    fun openJoinVault() {
        if (!locked) mutableState.update { it.copy(dialog = VaultDialog.JoinVault()) }
    }

    /** Closes the open dialog, ending any code exchange. */
    fun dismissDialog() {
        endCodeExchange()
        mutableState.update { it.copy(dialog = null) }
    }

    /** Creates a vault named [name]; a [personal] vault can never be shared. */
    fun createVault(name: String, personal: Boolean) {
        val trimmed = name.trim()
        if (trimmed.isEmpty() || mutableState.value.dialog !is VaultDialog.CreateVault) return
        mutableState.update { it.copy(dialog = VaultDialog.CreateVault(busy = true)) }
        launchGuarded {
            val created = guarded(lockEpoch, ::failAndClose) { source.createVault(trimmed, personal) }
                ?.getOrNull() ?: return@launchGuarded
            mutableState.update { it.copy(dialog = null) }
            effects.trySend(VaultsEffect.Message("Created vault “${created.name}”"))
            effects.trySend(VaultsEffect.ShowVault(created.reference))
            reloadVaults()
        }
    }

    /**
     * Looks up the owner of the vault [reference] names, so the dialog can
     * show its fingerprint for the user to compare before anything joins.
     */
    fun checkOwner(reference: String) {
        val trimmed = reference.trim()
        val dialog = mutableState.value.dialog as? VaultDialog.JoinVault ?: return
        if (trimmed.isEmpty() || dialog.busy) return
        mutableState.update { it.copy(dialog = VaultDialog.JoinVault(reference = trimmed, busy = true)) }
        launchGuarded {
            val owner = guarded(lockEpoch, ::failAndClose) { source.checkVaultOwner(trimmed) }
                ?.getOrNull() ?: return@launchGuarded
            mutableState.update { it.copy(dialog = VaultDialog.JoinVault(reference = trimmed, owner = owner)) }
        }
    }

    /** Joins the vault once the user compared the owner's fingerprint the dialog shows. */
    fun confirmJoin() {
        val dialog = mutableState.value.dialog as? VaultDialog.JoinVault ?: return
        val owner = dialog.owner ?: return
        if (dialog.busy) return
        mutableState.update { it.copy(dialog = dialog.copy(busy = true)) }
        launchGuarded {
            val joined = guarded(lockEpoch, ::failAndClose) { source.joinVault(dialog.reference, owner.fingerprint) }
                ?.getOrNull() ?: return@launchGuarded
            mutableState.update { it.copy(dialog = null) }
            effects.trySend(VaultsEffect.Message("Joined “${joined.name}”"))
            effects.trySend(VaultsEffect.ShowVault(joined.reference))
            reloadVaults()
        }
    }

    /**
     * Confirms the owner by comparing a six-digit code with them instead of
     * the fingerprint: first asks how the user proves who they are.
     */
    fun compareCodeInstead() {
        val dialog = mutableState.value.dialog as? VaultDialog.JoinVault ?: return
        if (dialog.owner == null || dialog.busy || dialog.code != null) return
        updateJoin { it.copy(busy = true) }
        launchGuarded {
            val passphraseRequired = guarded(lockEpoch, ::failAndClose) { source.codeNeedsPassphrase() }
                ?.getOrNull() ?: return@launchGuarded
            updateJoin { it.copy(busy = false, code = OwnerCode.Reauthenticate(passphraseRequired)) }
        }
    }

    /**
     * Runs the code exchange with the owner, re-authenticated by
     * [passphrase] (wiped once used) or a device prompt. Once the user says
     * the codes match, the owner is confirmed and the vault joins.
     */
    fun confirmOwnerWithCode(passphrase: SecretInput?) {
        val dialog = mutableState.value.dialog as? VaultDialog.JoinVault
        val owner = dialog?.owner
        if (locked || dialog == null || owner == null || dialog.code !is OwnerCode.Reauthenticate) {
            passphrase?.wipe()
            return
        }
        updateJoin { it.copy(busy = true, code = OwnerCode.Running) }
        codeExchange = viewModelScope.launch {
            coroutineScope {
                val watch = launch {
                    source.codeApproval.collect { pending ->
                        updateJoin { join ->
                            when {
                                join.code == null -> join
                                pending != null && pending.prompt.account == owner.did ->
                                    join.copy(code = OwnerCode.Compare(pending))
                                else -> join.copy(code = OwnerCode.Running)
                            }
                        }
                    }
                }
                val confirmed = guarded(lockEpoch, ::fail) { source.confirmAccountWithCode(owner.did, passphrase) }
                watch.cancel()
                if (confirmed?.isSuccess != true) {
                    updateJoin { it.copy(busy = false, code = null) }
                    return@coroutineScope
                }
                updateJoin { it.copy(owner = owner.copy(confirmed = true), code = null) }
                val joined = guarded(lockEpoch, ::failAndClose) { source.joinVault(dialog.reference, owner.fingerprint) }
                    ?.getOrNull() ?: return@coroutineScope
                mutableState.update { it.copy(dialog = null) }
                effects.trySend(VaultsEffect.Message("Confirmed the owner and joined “${joined.name}”"))
                effects.trySend(VaultsEffect.ShowVault(joined.reference))
                reloadVaults()
            }
        }
    }

    /** Leaves the code comparison: a code on screen is refused, and the exchange stops. */
    fun cancelOwnerCode() {
        endCodeExchange()
        updateJoin { it.copy(busy = false, code = null) }
    }

    private fun endCodeExchange() {
        (((mutableState.value.dialog as? VaultDialog.JoinVault)?.code) as? OwnerCode.Compare)?.approval?.reject()
        codeExchange?.cancel()
        codeExchange = null
    }

    private fun updateJoin(change: (VaultDialog.JoinVault) -> VaultDialog.JoinVault) {
        mutableState.update { state ->
            val join = state.dialog as? VaultDialog.JoinVault ?: return@update state
            state.copy(dialog = change(join))
        }
    }

    /**
     * Picks a system contact and saves it as the contact card: merged into
     * the existing card, else a new one in the card's vault, the selected
     * vault or the first vault.
     */
    fun syncContactCard() = busy {
        val contact = guarded(lockEpoch, ::fail) { dependencies.contactPicker.pickContact() }
            ?.getOrNull() ?: return@busy
        val card = mutableState.value.contactCard
        val vault = card?.vault
            ?: mutableState.value.selection?.vault
            ?: mutableState.value.vaults.firstOrNull { it.role != "reader" }?.reference
        if (vault == null) {
            fail(DernFailure.Failed("Create a vault before saving a contact card."))
            return@busy
        }
        val saved = guarded(lockEpoch, ::fail) {
            val existing = card?.let { source.item(it.vault, it.itemId) }
            source.saveItem(vault, existing?.edited(), ContactCards.input(contact, existing))
        }?.getOrNull() ?: return@busy
        dependencies.contactCardLinks.save(
            ContactCardLink(
                vault = vault,
                itemId = saved.itemId,
                systemContactUri = contact.contactUri,
                systemLookupKey = contact.lookupKey,
                systemDisplayName = contact.displayName,
                lastSyncedAt = now() / MILLISECONDS_PER_SECOND,
            ),
        )
        effects.trySend(VaultsEffect.Message("Synced contact card “${saved.name}”"))
        reloadDerived()
    }

    override fun onCleared() {
        dropEverything()
    }

    private suspend fun observe() {
        try {
            source.observeVaults().collect { list ->
                if (locked || lockEpoch.value != openedEpoch) return@collect
                mutableState.update { it.copy(vaults = list.vaults, loaded = true, verified = list.verified) }
                reloadDerived()
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: DernFailure) {
            // The cached list stays; the verification failed (offline, or
            // the sign-in expired).
            if (!locked && lockEpoch.value == openedEpoch) {
                mutableState.update { it.copy(loaded = true) }
                fail(e)
            }
        }
    }

    private suspend fun reloadVaults() {
        val vaults = guarded(lockEpoch, ::fail) { source.vaults() }?.getOrNull()
        if (vaults != null) mutableState.update { it.copy(vaults = vaults, loaded = true, verified = true) }
        reloadDerived()
    }

    /** Re-reads the search index and the outbox, and everything derived from them. */
    private suspend fun reloadDerived() {
        val fresh = guarded(lockEpoch, ::fail) { source.searchIndex() }?.getOrNull()
        if (fresh != null && !locked) {
            index = fresh
            val active = fresh.filter { !it.archived && !it.trashed }
            val link = dependencies.contactCardLinks.load()
            val card = ContactCards.find(fresh, link)
            mutableState.update {
                it.copy(
                    hits = ItemSearch.filter(fresh, it.query),
                    favourites = active.filter { item -> item.favorite }.sortedBy { item -> item.name.lowercase() },
                    activeItemCount = active.size,
                    contactCard = card,
                    contactCardLinkedName = link?.takeIf { card != null && it.itemId == card.itemId }
                        ?.systemDisplayName?.takeIf { name -> name.isNotBlank() },
                )
            }
        }
        val pending = guarded(lockEpoch, {}) { source.pendingWrites() }?.getOrNull()
        if (pending != null && !locked) mutableState.update { it.copy(pendingWrites = pending.size) }
    }

    private fun busy(block: suspend () -> Unit) {
        if (locked || mutableState.value.busy) return
        mutableState.update { it.copy(busy = true) }
        launchGuarded {
            try {
                block()
            } finally {
                if (!locked) mutableState.update { it.copy(busy = false) }
            }
        }
    }

    private fun launchGuarded(block: suspend () -> Unit) {
        if (locked) return
        viewModelScope.launch { block() }
    }

    private fun fail(failure: DernFailure) {
        if (!locked) effects.trySend(VaultsEffect.Failure(failure))
    }

    private fun failAndClose(failure: DernFailure) {
        mutableState.update { it.copy(dialog = null) }
        fail(failure)
    }

    /** A lock: forget the vaults, the index and the search, and stop reading. */
    private fun dropEverything() {
        locked = true
        index = emptyList()
        observing?.cancel()
        observing = null
        codeExchange?.cancel()
        codeExchange = null
        mutableState.value = VaultsHomeUiState()
    }

    companion object {
        private const val MILLISECONDS_PER_SECOND = 1000L

        /** Builds the home ViewModel over [dependencies]. */
        fun factory(dependencies: VaultsDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer { VaultsHomeViewModel(dependencies) }
        }
    }
}

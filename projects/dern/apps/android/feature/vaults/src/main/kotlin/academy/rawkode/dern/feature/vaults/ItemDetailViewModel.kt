package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SshKeyCheck
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentContent
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.data.edited
import academy.rawkode.dern.data.exportToDocument
import academy.rawkode.dern.security.SecretInput
import android.webkit.MimeTypeMap
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import java.nio.ByteBuffer
import java.nio.CharBuffer
import java.nio.charset.StandardCharsets
import java.util.Locale
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * A stored field of the item.
 *
 * @property secret Rust calls it secret: it is masked until revealed and
 *   copied as a secret.
 * @property totp it holds a TOTP secret: the screen shows the live code
 *   instead of the secret.
 */
data class DetailField(
    val key: String,
    val value: String,
    val secret: Boolean,
    val tier: FieldTier,
    val totp: Boolean,
)

/**
 * A custom field, at its position in its section.
 *
 * @property secret Rust says to mask its kind (S16).
 */
data class DetailSectionField(
    val section: Int,
    val index: Int,
    val sectionTitle: String,
    val label: String,
    val value: String,
    val kind: String,
    val secret: Boolean,
) {
    /** The key of its live TOTP code, when it holds a TOTP secret. */
    val totpKey: String?
        get() = if (kind == TOTP_KIND) "section:$section:$index" else null
}

/** A custom section and its fields. */
data class DetailSection(val title: String, val fields: List<DetailSectionField>)

/**
 * What the item detail shows. It holds decrypted values, so it lives only
 * in this session's ViewModel and is dropped on the first lock.
 *
 * @property vaultName the vault's name, when it is known.
 * @property secretKeys the keys of the stored fields Rust calls secret.
 * @property defaultContactCard the item is the stored default contact card.
 * @property sshKey for an `#SshKey` item, whether Rust found a usable
 *   keypair; `null` for other items or when the check could not run.
 */
data class ItemDetailView(
    val vault: String,
    val vaultName: String?,
    val itemId: String,
    val name: String,
    val kind: String,
    val favorite: Boolean,
    val archived: Boolean,
    val needsRotation: Boolean,
    val tags: List<String>,
    val notes: String?,
    val urls: List<UrlBindingEntry>,
    val fields: List<DetailField>,
    val sections: List<DetailSection>,
    val attachments: List<AttachmentSummary>,
    val secretKeys: Set<String>,
    val defaultContactCard: Boolean,
    val updatedAt: Long,
    val sshKey: SshKeyCheck? = null,
) {
    /** The item is a contact card candidate, with its actions. */
    val isIdentity: Boolean
        get() = kind == IDENTITY_KIND

    /** The item's key pair was never usable: the screen warns and offers a new one. */
    val unusableSshKey: Boolean
        get() = sshKey == SshKeyCheck.NOT_A_KEYPAIR
}

/** A live TOTP code, or why there is none. */
data class TotpDisplay(val code: String?, val remaining: Int, val period: Int)

/** A version in the history sheet: when and by which device, never a value. */
data class HistoryVersion(
    val version: ULong,
    val previous: ULong?,
    val name: String,
    val updatedAt: Long,
    val authorDevice: String,
)

/**
 * One change between two versions. A secret's values are never kept:
 * [concealed] rows show only that the value changed.
 */
data class DiffRow(
    val key: String,
    val change: String,
    val oldValue: String?,
    val newValue: String?,
    val concealed: Boolean,
)

/** The version history sheet. */
data class HistoryState(
    val loading: Boolean = true,
    val versions: List<HistoryVersion> = emptyList(),
    val expanded: ULong? = null,
    val diffs: Map<ULong, List<DiffRow>> = emptyMap(),
    val restoreCandidate: HistoryVersion? = null,
)

/**
 * The item detail screen.
 *
 * @property confirmTrash the user asked to move the item to Trash and must confirm.
 * @property pendingDownload the attachment waiting for the user to confirm saving it unencrypted.
 * @property pendingDelete the attachment waiting for the user to confirm its removal.
 * @property addingAttachment the add attachment sheet is open.
 * @property confirmNewSshKey the user asked to replace an unusable key pair and must confirm.
 */
data class ItemDetailUiState(
    val loading: Boolean = true,
    val item: ItemDetailView? = null,
    val totpCodes: Map<String, TotpDisplay> = emptyMap(),
    val busy: Boolean = false,
    val confirmTrash: Boolean = false,
    val pendingDownload: AttachmentSummary? = null,
    val pendingDelete: AttachmentSummary? = null,
    val addingAttachment: Boolean = false,
    val history: HistoryState? = null,
    val confirmNewSshKey: Boolean = false,
)

/** A one-shot outcome of the item detail. */
sealed interface ItemDetailEffect {
    /** A short confirmation, for the snackbar. Never carries a secret. */
    data class Message(val text: String) : ItemDetailEffect

    /** A call failed; the snackbar shows its user-safe text. */
    data class Failure(val failure: DernFailure) : ItemDetailEffect

    /** The item went to Trash: leave it. */
    data object Closed : ItemDetailEffect
}

/** The custom field kind that holds a TOTP secret. */
const val TOTP_KIND = "totp"

/** The stored field that holds a TOTP secret. */
const val TOTP_FIELD = "totp"

/** The stored field that holds a login's password. */
internal const val PASSWORD_FIELD = "password"

/** What a secret's change shows in the history: never the value. */
const val CONCEALED_CHANGE = "[concealed value changed]"

/**
 * One item: its fields (secret ones masked, by Rust's rules), the live TOTP
 * codes, the URLs, the custom sections, notes and attachments, with the
 * favourite, archive, Trash, history and contact card actions.
 *
 * Copies go through [ItemDetailDependencies.clipboard] only: item fields by
 * name and custom fields by position, so Rust reads the value and decides
 * whether it is a secret; TOTP codes as secrets; URLs as public values.
 *
 * Session-scoped: it drops the item, the codes and every open dialog on the
 * first lock epoch change and ignores answers that arrive after a lock.
 */
class ItemDetailViewModel(
    private val dependencies: ItemDetailDependencies,
    private val vault: String,
    private val itemId: String,
    private val tickMillis: Long = 1_000L,
) : ViewModel(), ItemDetailActions {
    private val source = dependencies.source
    private val lockEpoch = dependencies.lock.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(ItemDetailUiState())
    private val effects = Channel<ItemDetailEffect>(Channel.BUFFERED)
    private var locked = false
    private var loading: Job? = null
    private var ticker: Job? = null
    private var started = false

    /** What the screen shows. */
    val state: StateFlow<ItemDetailUiState> = mutableState.asStateFlow()

    /** Messages, failures and leaving, each delivered once. */
    val effect: Flow<ItemDetailEffect> = effects.receiveAsFlow()

    init {
        viewModelScope.launch {
            lockEpoch.collect { epoch -> if (epoch != openedEpoch) drop() }
        }
    }

    /** Reads the item again: when shown, and after a change. */
    fun reload() {
        if (locked) return
        loading?.cancel()
        loading = viewModelScope.launch {
            val read = guarded(lockEpoch, ::fail) { read() } ?: return@launch
            if (locked) return@launch
            val view = read.getOrNull()
            mutableState.update { it.copy(loading = false, item = view ?: it.item) }
            if (view != null && started) refreshCodes()
        }
    }

    /** The screen is visible: the TOTP codes tick every second. */
    fun onStart() {
        started = true
        if (locked || ticker?.isActive == true) return
        ticker = viewModelScope.launch {
            while (isActive && !locked) {
                refreshCodes()
                delay(tickMillis)
            }
        }
    }

    /** The screen stopped: no code is computed or kept while nobody sees it. */
    fun onStop() {
        started = false
        ticker?.cancel()
        ticker = null
        mutableState.update { it.copy(totpCodes = emptyMap()) }
    }

    // ── Copies ────────────────────────────────────────────────────────────

    /** Copies a stored field: Rust reads it and decides whether it is a secret. */
    override fun copyField(field: DetailField) = copy(
        message = "Copied ${fieldLabelInSentence(field.key)}",
        // After a password the login's one-time code is what is needed next.
        clip = CopiedClip(
            fieldLabel(field.key),
            ItemReference(vault, itemId).takeIf {
                field.key == PASSWORD_FIELD && mutableState.value.item?.fields.orEmpty().any { it.totp }
            },
        ),
    ) {
        dependencies.clipboard.copyField(vault, itemId, field.key)
    }

    /**
     * Copies a custom field: Rust reads it by position, checks the position
     * still holds this section and label, and copies it as a secret.
     */
    override fun copySectionField(field: DetailSectionField) = copy("Copied ${field.label}", CopiedClip(field.label)) {
        dependencies.clipboard.copySectionField(vault, itemId, field.section, field.index, field.sectionTitle, field.label)
    }

    /** Copies a live TOTP code, as a secret. */
    override fun copyTotp(key: String) {
        val code = mutableState.value.totpCodes[key]?.code ?: return
        copy("Copied the one-time code", CopiedClip("Code")) {
            dependencies.clipboard.copySecret(SecretCopyKind.TOTP_CODE, code)
        }
    }

    /** Copies a URL: public, not a secret. */
    override fun copyUrl(url: UrlBindingEntry) = copy("Copied the URL") { dependencies.clipboard.copyPublic(url.url) }

    // ── Item actions ──────────────────────────────────────────────────────

    /** Pins or unpins the item as a favourite. */
    override fun toggleFavorite() {
        val item = mutableState.value.item ?: return
        change(if (item.favorite) "Removed from favourites" else "Added to favourites") {
            source.setFavorite(vault, itemId, !item.favorite)
        }
    }

    /** Archives or unarchives the item. */
    override fun toggleArchived() {
        val item = mutableState.value.item ?: return
        change(if (item.archived) "Unarchived “${item.name}”" else "Archived “${item.name}”") {
            source.setArchived(vault, itemId, !item.archived)
        }
    }

    /** Asks the user to confirm moving the item to Trash. Nothing moves yet. */
    override fun requestTrash() {
        if (!locked && mutableState.value.item != null) mutableState.update { it.copy(confirmTrash = true) }
    }

    /** The user kept the item. */
    override fun dismissTrash() {
        mutableState.update { it.copy(confirmTrash = false) }
    }

    /** The user confirmed: moves the item to Trash and leaves it. */
    override fun confirmTrash() {
        val item = mutableState.value.item ?: return
        mutableState.update { it.copy(confirmTrash = false) }
        busy {
            guarded(lockEpoch, ::fail) { source.trash(vault, itemId) }?.getOrNull() ?: return@busy
            effects.trySend(ItemDetailEffect.Message("Moved “${item.name}” to Trash"))
            effects.trySend(ItemDetailEffect.Closed)
        }
    }

    /** Makes this item the default contact card. */
    override fun setDefaultContactCard() {
        val item = mutableState.value.item ?: return
        if (locked || !item.isIdentity) return
        val links = dependencies.contactCardLinks
        val current = links.load()?.takeIf { it.vault == vault && it.itemId == itemId }
        links.save(current ?: ContactCardLink(vault = vault, itemId = itemId))
        mutableState.update { state -> state.copy(item = state.item?.copy(defaultContactCard = true)) }
        effects.trySend(ItemDetailEffect.Message("“${item.name}” is your contact card"))
    }

    /** Picks a system contact and merges it into this contact card. */
    override fun syncFromSystemContact() {
        if (mutableState.value.item?.isIdentity != true) return
        busy {
            val contact = guarded(lockEpoch, ::fail) { dependencies.contactPicker.pickContact() }
                ?.getOrNull() ?: return@busy
            val saved = guarded(lockEpoch, ::fail) {
                val existing = source.item(vault, itemId)
                source.saveItem(existing.edited(), ContactCards.input(contact, existing))
            }?.getOrNull() ?: return@busy
            dependencies.contactCardLinks.save(
                ContactCardLink(
                    vault = vault,
                    itemId = saved.itemId,
                    systemContactUri = contact.contactUri,
                    systemLookupKey = contact.lookupKey,
                    systemDisplayName = contact.displayName,
                    lastSyncedAt = System.currentTimeMillis() / 1_000L,
                ),
            )
            effects.trySend(ItemDetailEffect.Message("Synced contact card “${saved.name}”"))
            reload()
        }
    }

    // ── SSH key ───────────────────────────────────────────────────────────

    /** Asks the user to confirm replacing the item's unusable key pair. Nothing changes yet. */
    override fun requestNewSshKey() {
        if (!locked && mutableState.value.item?.unusableSshKey == true) {
            mutableState.update { it.copy(confirmNewSshKey = true) }
        }
    }

    /** The user kept the key as it is. */
    override fun dismissNewSshKey() {
        mutableState.update { it.copy(confirmNewSshKey = false) }
    }

    /**
     * The user confirmed: Rust generates a new key pair of the same
     * algorithm, keeping the old key's comment, and the item is saved with
     * it through the outbox. The old values stay in the item's history.
     * The new key has no passphrase, so a passphrase field for the old one
     * is left out. Only an item Rust called unusable is replaced.
     */
    override fun confirmNewSshKey() {
        if (!mutableState.value.confirmNewSshKey) return
        mutableState.update { it.copy(confirmNewSshKey = false) }
        if (mutableState.value.item?.unusableSshKey != true) return
        busy {
            guarded(lockEpoch, ::fail) {
                val existing = source.item(vault, itemId)
                val publicKey = existing.fields.firstOrNull { it.key == PUBLIC_KEY_FIELD }?.value.orEmpty()
                val generated = source.generateSshKey(SshKeys.algorithmOf(publicKey), SshKeys.commentOf(publicKey))
                source.saveItem(existing.edited(), SshKeys.replaced(existing, generated))
            }?.getOrNull() ?: return@busy
            effects.trySend(ItemDetailEffect.Message(ItemDetailTexts.NEW_SSH_KEY_SAVED))
            reload()
        }
    }

    // ── History ───────────────────────────────────────────────────────────

    /** Opens the version history. Only versions and dates are kept, never their values. */
    override fun openHistory() {
        if (locked || mutableState.value.item == null) return
        mutableState.update { it.copy(history = HistoryState()) }
        viewModelScope.launch {
            val listed = guarded(lockEpoch, ::fail) { source.history(vault, itemId).toHistory() } ?: return@launch
            if (locked) return@launch
            mutableState.update { state ->
                val history = state.history ?: return@update state
                state.copy(history = history.copy(loading = false, versions = listed.getOrNull().orEmpty()))
            }
        }
    }

    /** Closes the version history and forgets what it showed. */
    override fun closeHistory() {
        mutableState.update { it.copy(history = null) }
    }

    /** Shows (or hides) what [version] changed from the one before it. */
    override fun toggleVersion(version: HistoryVersion) {
        val history = mutableState.value.history ?: return
        if (history.expanded == version.version) {
            mutableState.update { it.copy(history = history.copy(expanded = null)) }
            return
        }
        mutableState.update { it.copy(history = history.copy(expanded = version.version)) }
        val previous = version.previous ?: return
        if (version.version in history.diffs) return
        viewModelScope.launch {
            val rows = guarded(lockEpoch, ::fail) {
                val secretKeys = mutableState.value.item?.secretKeys.orEmpty()
                source.versionDiff(vault, itemId, previous, version.version).map { it.row(secretKeys) }
            } ?: return@launch
            if (locked) return@launch
            val diff = rows.getOrNull() ?: return@launch
            mutableState.update { state ->
                val current = state.history ?: return@update state
                state.copy(history = current.copy(diffs = current.diffs + (version.version to diff)))
            }
        }
    }

    /** Asks the user to confirm restoring [version]. */
    override fun requestRestore(version: HistoryVersion) {
        val history = mutableState.value.history ?: return
        if (!locked) mutableState.update { it.copy(history = history.copy(restoreCandidate = version)) }
    }

    /** The user kept the current version. */
    override fun dismissRestore() {
        mutableState.update { state -> state.copy(history = state.history?.copy(restoreCandidate = null)) }
    }

    /** The user confirmed: restores the version waiting in [HistoryState.restoreCandidate]. */
    override fun confirmRestore() {
        val candidate = mutableState.value.history?.restoreCandidate ?: return
        mutableState.update { it.copy(history = null) }
        change("Restored version ${candidate.version}") {
            source.restoreVersion(vault, itemId, candidate.version)
        }
    }

    // ── Attachments ───────────────────────────────────────────────────────

    /** Opens the add attachment sheet. */
    override fun openAddAttachment() {
        if (!locked && mutableState.value.item != null) mutableState.update { it.copy(addingAttachment = true) }
    }

    /** Closes the add attachment sheet. */
    override fun closeAddAttachment() {
        mutableState.update { it.copy(addingAttachment = false) }
    }

    /**
     * Lets the user pick a file (at most 32 MB, read through a bounded
     * stream) and attaches it encrypted. Its bytes are zeroed afterwards.
     */
    override fun attachFile() {
        mutableState.update { it.copy(addingAttachment = false) }
        busy {
            val picked: BoundedBytes = guarded(lockEpoch, ::fail) {
                dependencies.documents.pickForOpen(listOf("*/*"))
            }?.getOrNull() ?: return@busy
            val name = picked.displayName?.takeIf { it.isNotBlank() } ?: "attachment"
            try {
                upload(name, mimeTypeOf(name), picked.bytes)
            } finally {
                picked.bytes.fill(0)
            }
        }
    }

    /**
     * Attaches typed text as `text/plain` under [filename]. The text comes
     * from a secret field and is wiped, as are its encoded bytes.
     */
    override fun attachText(filename: String, text: SecretInput) {
        val name = filename.trim()
        if (name.isEmpty() || text.isEmpty) {
            text.wipe()
            fail(DernFailure.Failed("Give the attachment a name and some text."))
            return
        }
        mutableState.update { it.copy(addingAttachment = false) }
        val bytes = text.use { characters -> encode(characters) }
        busy {
            try {
                upload(name, "text/plain", bytes)
            } finally {
                bytes.fill(0)
            }
        }
    }

    /** Asks the user to confirm saving [attachment] to a file, unencrypted. */
    override fun requestDownload(attachment: AttachmentSummary) {
        if (!locked) mutableState.update { it.copy(pendingDownload = attachment) }
    }

    /** The user cancelled the download. */
    override fun dismissDownload() {
        mutableState.update { it.copy(pendingDownload = null) }
    }

    /**
     * The user confirmed: picks the destination (the picker is hinted to
     * local storage), then decrypts the attachment and writes it straight
     * to that document. A lock or a failure deletes the document.
     */
    override fun confirmDownload() {
        val attachment = mutableState.value.pendingDownload ?: return
        mutableState.update { it.copy(pendingDownload = null) }
        busy {
            guarded(lockEpoch, ::fail) {
                dependencies.documents.exportToDocument(
                    lock = dependencies.lock,
                    name = attachment.filename,
                    mimeType = attachment.mimeType.ifBlank { "application/octet-stream" },
                    content = DocumentContent.Plaintext,
                ) { source.downloadAttachment(vault, itemId, attachment.blobId) }
            }?.getOrNull() ?: return@busy
            effects.trySend(ItemDetailEffect.Message("Saved “${attachment.filename}”"))
        }
    }

    /** Asks the user to confirm removing [attachment]. */
    override fun requestDeleteAttachment(attachment: AttachmentSummary) {
        if (!locked) mutableState.update { it.copy(pendingDelete = attachment) }
    }

    /** The user kept the attachment. */
    override fun dismissDeleteAttachment() {
        mutableState.update { it.copy(pendingDelete = null) }
    }

    /** The user confirmed: removes the attachment waiting in [ItemDetailUiState.pendingDelete]. */
    override fun confirmDeleteAttachment() {
        val attachment = mutableState.value.pendingDelete ?: return
        mutableState.update { it.copy(pendingDelete = null) }
        change("Removed “${attachment.filename}”") { source.deleteAttachment(vault, itemId, attachment.blobId) }
    }

    override fun onCleared() {
        drop()
    }

    // ── Internals ─────────────────────────────────────────────────────────

    private suspend fun upload(name: String, mimeType: String, bytes: ByteArray) {
        guarded(lockEpoch, ::fail) { source.uploadAttachment(vault, itemId, name, mimeType, bytes) }
            ?.getOrNull() ?: return
        effects.trySend(ItemDetailEffect.Message("Attached “$name”"))
        reload()
    }

    private suspend fun read(): ItemDetailView {
        val detail = source.item(vault, itemId)
        val tiers = try {
            source.itemTypes(vault).firstOrNull { it.kind == detail.kind }?.fields.orEmpty()
                .associate { it.key to it.tier }
        } catch (_: DernFailure) {
            emptyMap()
        }
        val vaultName = try {
            source.vaultName(vault)
        } catch (e: DernFailure.Locked) {
            throw e
        } catch (_: DernFailure) {
            null
        }
        val secretKeys = source.secretKeys(detail)
        val secretCustomKinds = source.secretCustomKinds(detail)
        val link = dependencies.contactCardLinks.load()
        val sshKey = if (detail.kind == SSH_KEY_KIND) {
            try {
                source.checkSshKey(vault, itemId)
            } catch (e: DernFailure.Locked) {
                throw e
            } catch (_: DernFailure) {
                // The warning is advice: an item that could not be checked shows none.
                null
            }
        } else {
            null
        }
        val contactCard = link?.vault == vault && link.itemId == itemId
        return detail.view(vaultName, tiers, secretKeys, secretCustomKinds, contactCard, sshKey)
    }

    private suspend fun refreshCodes() {
        val item = mutableState.value.item ?: return
        val secrets = buildMap {
            item.fields.filter { it.totp }.forEach { put("field:${it.key}", it.value) }
            item.sections.flatMap { it.fields }.forEach { field -> field.totpKey?.let { put(it, field.value) } }
        }
        if (secrets.isEmpty()) return
        val codes = secrets.mapValues { (_, secret) ->
            val code = guarded(lockEpoch, onFailure = {}) { source.totpNow(secret) } ?: return
            code.getOrNull()?.let { TotpDisplay(it.code, it.remaining.toInt(), it.period.toInt()) }
                ?: TotpDisplay(code = null, remaining = 0, period = 0)
        }
        if (locked || !started) return
        mutableState.update { it.copy(totpCodes = codes) }
    }

    /** Runs a copy. The shell's countdown says what [clip] was; a copy without one gets [message]. */
    private fun copy(message: String, clip: CopiedClip? = null, block: suspend () -> Unit) {
        if (locked) return
        viewModelScope.launch {
            guarded(lockEpoch, ::fail) { block() }?.getOrNull() ?: return@launch
            if (clip != null && dependencies.clipboard.expiry.value != null) {
                dependencies.clipboard.describe(clip)
            } else {
                effects.trySend(ItemDetailEffect.Message(message))
            }
        }
    }

    private fun change(message: String, block: suspend () -> Unit) = busy {
        guarded(lockEpoch, ::fail) { block() }?.getOrNull() ?: return@busy
        effects.trySend(ItemDetailEffect.Message(message))
        reload()
    }

    private fun busy(block: suspend () -> Unit) {
        if (locked || mutableState.value.busy) return
        mutableState.update { it.copy(busy = true) }
        viewModelScope.launch {
            try {
                block()
            } finally {
                if (!locked) mutableState.update { it.copy(busy = false) }
            }
        }
    }

    private fun fail(failure: DernFailure) {
        if (!locked) effects.trySend(ItemDetailEffect.Failure(failure))
    }

    private fun drop() {
        locked = true
        loading?.cancel()
        ticker?.cancel()
        mutableState.value = ItemDetailUiState(loading = false)
    }

    companion object {
        /** Builds the item detail ViewModel for one item over [dependencies]. */
        fun factory(dependencies: ItemDetailDependencies, vault: String, itemId: String): ViewModelProvider.Factory =
            viewModelFactory { initializer { ItemDetailViewModel(dependencies, vault, itemId) } }

        /** The MIME type a file named [name] most likely has. */
        internal fun mimeTypeOf(name: String): String {
            val extension = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
            return MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "application/octet-stream"
        }

        /** [characters] as UTF-8, through buffers that are zeroed afterwards. */
        internal fun encode(characters: CharArray): ByteArray {
            val buffer: ByteBuffer = StandardCharsets.UTF_8.encode(CharBuffer.wrap(characters))
            val bytes = ByteArray(buffer.remaining())
            buffer.get(bytes)
            if (buffer.hasArray()) buffer.array().fill(0)
            return bytes
        }
    }
}

private fun ItemDetail.view(
    vaultName: String?,
    tiers: Map<String, FieldTier>,
    secretKeys: Set<String>,
    secretCustomKinds: Set<String>,
    defaultContactCard: Boolean,
    sshKey: SshKeyCheck?,
) =
    ItemDetailView(
        vault = vault,
        vaultName = vaultName,
        itemId = itemId,
        name = name,
        kind = kind,
        favorite = favorite,
        archived = archived,
        needsRotation = needsRotation,
        tags = tags,
        notes = notes?.takeIf { it.isNotEmpty() },
        urls = urls,
        fields = orderedFields(
            fields.map { field ->
                DetailField(
                    key = field.key,
                    value = field.value,
                    secret = field.key in secretKeys,
                    tier = tiers[field.key] ?: FieldTier.PRIMARY,
                    totp = field.key.equals(TOTP_FIELD, ignoreCase = true),
                )
            },
            declared = tiers.keys.toList(),
        ),
        sections = sections.mapIndexed { sectionIndex, section ->
            DetailSection(
                title = section.title,
                fields = section.fields.mapIndexed { index, field ->
                    DetailSectionField(
                        section = sectionIndex,
                        index = index,
                        sectionTitle = section.title,
                        label = field.label,
                        value = field.value,
                        kind = field.kind,
                        secret = field.kind in secretCustomKinds,
                    )
                },
            )
        },
        attachments = attachments,
        secretKeys = secretKeys,
        defaultContactCard = defaultContactCard,
        updatedAt = updatedAt.toLong(),
        sshKey = sshKey,
    )

/** The versions, newest first, each with the one before it; their values are dropped here. */
private fun List<ItemHistoryVersion>.toHistory(): List<HistoryVersion> {
    val newestFirst = sortedByDescending { it.version }
    return newestFirst.mapIndexed { index, version ->
        HistoryVersion(
            version = version.version,
            previous = newestFirst.getOrNull(index + 1)?.version,
            name = version.name,
            updatedAt = version.updatedAt.toLong(),
            authorDevice = version.authorDevice,
        )
    }
}

/**
 * A diff entry for the sheet. Rust flags the secret entries; a key the
 * item's own fields call secret, and every custom field, is concealed too.
 */
private fun ItemVersionDiffEntry.row(secretKeys: Set<String>): DiffRow {
    val concealed = secret || key in secretKeys || CUSTOM_FIELD_SEPARATOR in key
    return DiffRow(
        key = key,
        change = change,
        oldValue = if (concealed) null else oldValue,
        newValue = if (concealed) null else newValue,
        concealed = concealed,
    )
}

/** How Rust names a custom field in a diff: "Section · Label". */
private const val CUSTOM_FIELD_SEPARATOR = " · "

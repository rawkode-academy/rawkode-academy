package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.edited
import academy.rawkode.dern.ui.text.SecretFieldState
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A one-shot outcome of the item editor. */
sealed interface ItemEditorEffect {
    /** A call failed; the snackbar shows its user-safe text. */
    data class Failure(val failure: DernFailure) : ItemEditorEffect

    /** The item was queued: leave the editor, and the shell shows [notice]. */
    data class Saved(val notice: String) : ItemEditorEffect
}

/** What the item editor's controls do. [ItemEditorViewModel] does it. */
interface ItemEditorActions {
    /** The state of the secret field at [slot]; its value never leaves it but through a save. */
    fun secret(slot: SecretSlot): SecretFieldState

    /** True when leaving would lose something: the screen asks first. Reads Compose state. */
    val hasUnsavedChanges: Boolean

    fun setName(name: String)
    fun selectKind(kind: String)
    fun selectVault(reference: String)
    fun setFieldValue(key: String, value: String)
    fun showField(key: String)
    fun showNotes()
    fun showTags()
    fun toggleSecondary()
    fun toggleTertiary()
    fun setTags(tags: String)
    fun addEnvVariable()
    fun setEnvKey(id: Long, key: String)
    fun removeEnvVariable(id: Long)
    fun openAddUrl()
    fun closeAddUrl()
    fun addUrl(url: String, mode: String)
    fun removeUrl(index: Int)
    fun addField()
    fun addSection()
    fun setSectionTitle(sectionId: Long, title: String)
    fun removeSection(sectionId: Long)
    fun addSectionField(sectionId: Long)
    fun setSectionFieldLabel(sectionId: Long, fieldId: Long, label: String)
    fun setSectionFieldKind(sectionId: Long, fieldId: Long, kind: String)
    fun removeSectionField(sectionId: Long, fieldId: Long)
    fun pickFile()
    fun removeFile(id: Long)
    fun generate(target: GeneratorTarget)
    fun openGeneratorOptions(target: GeneratorTarget)
    fun closeGeneratorOptions()
    fun generateWith(generator: FieldGenerator)
    fun describe(generator: FieldGenerator): String
    fun setSshAlgorithm(algorithm: SshKeyAlgorithm)
    fun setSshComment(comment: String)
    fun generateSshKeypair()
    fun save()
    fun discard()
}

/**
 * Creates or edits one item: the type's fields (picked from the vault's
 * CUE types for a new item), in the vault it goes to, each secret one typed into a secret field
 * whose keyboard neither suggests nor learns; "Generate" in Rust with the
 * item's first URL as its label; the one-step SSH keypair (Ed25519 or
 * ML-DSA-44 + Ed25519, WP-C7); `#Env` variables; URL bindings with their
 * match mode; custom sections; tags and notes. A new login starts with a
 * password made for it and a name taken from its site. Favourite and
 * archive are the item screen's, and a save keeps them.
 *
 * Secret values live only in [SecretFieldState]s owned here, never in
 * [state]. A save reads them once into the [RichItemInput] Rust takes and
 * queues it in the offline outbox; the repository then schedules the sync
 * and clears the autofill login index. Files picked for the item are held
 * in memory until then, and attached once the item is published: a file
 * cannot wait in the outbox. Every secret and file is wiped after a save,
 * on the first lock epoch change and when the editor is cleared.
 */
class ItemEditorViewModel(
    private val dependencies: ItemEditorDependencies,
    vault: String?,
    private val itemId: String?,
    private var handed: PasswordForLogin? = null,
) : ViewModel(), ItemEditorActions {
    private val source = dependencies.source
    private val generator = dependencies.generator
    private val lockEpoch = dependencies.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(ItemEditorUiState(isNew = itemId == null, vault = vault.orEmpty()))
    private val effects = Channel<ItemEditorEffect>(Channel.BUFFERED)
    private val secrets = mutableMapOf<SecretSlot, SecretFieldState>()
    private val fileBytes = mutableMapOf<Long, ByteArray>()
    private var nextId = 0L
    private var locked = false
    private var loaded = false
    private var edited: EditedItem? = null
    private var favorite = false
    private var archived = false

    // The name taken from the site, until the user types one.
    private var nameFromSite: String? = null

    // The password is one Dern offered, not one the user asked for.
    private var passwordOffered = false

    /** What the screen shows. Holds no secret value. */
    val state: StateFlow<ItemEditorUiState> = mutableState.asStateFlow()

    /** Failures and the save, each delivered once. */
    val effect: Flow<ItemEditorEffect> = effects.receiveAsFlow()

    init {
        viewModelScope.launch {
            lockEpoch.collect { epoch -> if (epoch != openedEpoch) drop() }
        }
    }

    /** Reads the types and the item, once. */
    fun load() {
        if (locked || loaded) return
        loaded = true
        viewModelScope.launch {
            val read = guarded(lockEpoch, ::fail) { read() } ?: return@launch
            if (locked) return@launch
            if (read.isFailure) mutableState.update { it.copy(loading = false, unavailable = true) } else offerPassword()
        }
    }

    override fun secret(slot: SecretSlot): SecretFieldState =
        secrets.getOrPut(slot) { SecretFieldState(keepWhileHidden = true) }

    override val hasUnsavedChanges: Boolean
        get() = mutableState.value.changed || secrets.values.any { it.edited }

    // ── Name, type and fields ───────────────────────────────────────────

    override fun setName(name: String) = change { it.copy(name = name) }

    /** Changes a new item's type; values of the fields both types have are kept. */
    override fun selectKind(kind: String) {
        val current = mutableState.value
        if (locked || !current.isNew || current.kind == kind || current.loading) return
        val type = current.types.firstOrNull { it.kind == kind } ?: return
        viewModelScope.launch {
            val secretKeys = guarded(lockEpoch, ::fail) { secretKeysOf(current.vault, type) }?.getOrNull() ?: return@launch
            if (locked || mutableState.value.saving || mutableState.value.vault != current.vault) return@launch
            applyKind(type, secretKeys)
            offerPassword()
        }
    }

    /**
     * Puts a new item in the vault [reference] instead. That vault's own
     * types and rules apply from then on; the item keeps its type when the
     * vault has it.
     */
    override fun selectVault(reference: String) {
        val current = mutableState.value
        if (locked || !current.isNew || current.loading || current.saving || current.vault == reference) return
        if (current.vaults.none { it.reference == reference }) return
        viewModelScope.launch {
            val (types, type, secretKeys) = guarded(lockEpoch, ::fail) {
                val types = source.itemTypes(reference)
                val type = types.firstOrNull { it.kind == mutableState.value.kind } ?: startingType(types)
                Triple(types, type, secretKeysOf(reference, type))
            }?.getOrNull() ?: return@launch
            if (locked || mutableState.value.saving) return@launch
            mutableState.update { it.copy(vault = reference, types = types) }
            applyKind(type, secretKeys)
            offerPassword()
        }
    }

    override fun setFieldValue(key: String, value: String) = change { state ->
        val fields = state.fields.map { if (it.key == key && !it.secret) it.copy(value = value) else it }
        val named = state.name.isNotEmpty() && state.name != nameFromSite
        if (!state.isNew || named || key != state.website?.key) return@change state.copy(fields = fields)
        nameFromSite = suggestedName(value)
        state.copy(fields = fields, name = nameFromSite.orEmpty())
    }

    /** Shows an optional field with the first ones. */
    override fun showField(key: String) = mutableState.update { state ->
        state.copy(fields = state.fields.map { if (it.key == key) it.copy(tier = FieldTier.PRIMARY) else it })
    }

    override fun showNotes() = mutableState.update { it.copy(notesShown = true) }

    override fun showTags() = mutableState.update { it.copy(tagsShown = true) }

    override fun toggleSecondary() = mutableState.update {
        val expanded = !it.secondaryExpanded
        it.copy(secondaryExpanded = expanded, tertiaryExpanded = it.tertiaryExpanded && expanded)
    }

    override fun toggleTertiary() = mutableState.update { it.copy(tertiaryExpanded = !it.tertiaryExpanded) }

    // ── Organise ────────────────────────────────────────────────────────

    override fun setTags(tags: String) = change { it.copy(tags = tags) }

    // ── #Env variables ──────────────────────────────────────────────────

    override fun addEnvVariable() = change { it.copy(envVariables = it.envVariables + EnvVariable(newId(), "")) }

    override fun setEnvKey(id: Long, key: String) = change { state ->
        state.copy(envVariables = state.envVariables.map { if (it.id == id) it.copy(key = key) else it })
    }

    override fun removeEnvVariable(id: Long) {
        forget(SecretSlot.EnvValue(id))
        change { state -> state.copy(envVariables = state.envVariables.filterNot { it.id == id }) }
    }

    // ── URL bindings ────────────────────────────────────────────────────

    override fun openAddUrl() {
        if (!locked) mutableState.update { it.copy(addingUrl = true) }
    }

    override fun closeAddUrl() = mutableState.update { it.copy(addingUrl = false) }

    /** Binds [url] (a web address or an `androidapp://` URI) with the match [mode] autofill uses. */
    override fun addUrl(url: String, mode: String) {
        val trimmed = webAddress(url)
        if (trimmed.isEmpty() || mode !in URL_MATCH_MODES) return
        change { it.copy(addingUrl = false, urls = it.urls + UrlBindingEntry(trimmed, mode, null)) }
    }

    override fun removeUrl(index: Int) = change { state ->
        state.copy(urls = state.urls.filterIndexed { position, _ -> position != index })
    }

    // ── Custom sections ─────────────────────────────────────────────────

    /** Adds a field of the user's own: to the last section, or to a first one. */
    override fun addField() {
        val section = mutableState.value.sections.lastOrNull { !isInternalSection(it.title) }
        if (section == null) addSection() else addSectionField(section.id)
    }

    override fun addSection() = change { state ->
        state.copy(sections = state.sections + EditorSection(newId(), "Custom", listOf(EditorSectionField(newId(), "", "text"))))
    }

    override fun setSectionTitle(sectionId: Long, title: String) = changeSection(sectionId) { it.copy(title = title) }

    override fun removeSection(sectionId: Long) {
        mutableState.value.sections.firstOrNull { it.id == sectionId }?.fields?.forEach {
            forget(SecretSlot.SectionValue(it.id))
        }
        change { state -> state.copy(sections = state.sections.filterNot { it.id == sectionId }) }
    }

    override fun addSectionField(sectionId: Long) =
        changeSection(sectionId) { it.copy(fields = it.fields + EditorSectionField(newId(), "", "text")) }

    override fun setSectionFieldLabel(sectionId: Long, fieldId: Long, label: String) =
        changeSection(sectionId) { section ->
            section.copy(fields = section.fields.map { if (it.id == fieldId) it.copy(label = label) else it })
        }

    override fun setSectionFieldKind(sectionId: Long, fieldId: Long, kind: String) {
        if (kind !in CUSTOM_FIELD_KINDS) return
        changeSection(sectionId) { section ->
            section.copy(fields = section.fields.map { if (it.id == fieldId) it.copy(kind = kind) else it })
        }
    }

    override fun removeSectionField(sectionId: Long, fieldId: Long) {
        forget(SecretSlot.SectionValue(fieldId))
        changeSection(sectionId) { section -> section.copy(fields = section.fields.filterNot { it.id == fieldId }) }
    }

    // ── Files ───────────────────────────────────────────────────────────

    /** Lets the user pick a file, which the save attaches encrypted. */
    override fun pickFile() {
        val current = mutableState.value
        if (locked || current.loading || current.saving || current.picking) return
        mutableState.update { it.copy(picking = true) }
        viewModelScope.launch {
            try {
                val picked = guarded(lockEpoch, ::fail) { dependencies.documents.pickForOpen(listOf("*/*")) }
                    ?.getOrNull() ?: return@launch
                if (locked || mutableState.value.saving) {
                    picked.bytes.fill(0)
                    return@launch
                }
                if (fileBytes.values.sumOf { it.size } + picked.bytes.size > MAXIMUM_FILES_BYTES) {
                    picked.bytes.fill(0)
                    fail(DernFailure.Failed(FILES_TOO_LARGE_TEXT))
                    return@launch
                }
                val file = EditorFile(
                    id = newId(),
                    name = picked.displayName?.takeIf { it.isNotBlank() } ?: "attachment",
                    sizeBytes = picked.bytes.size.toULong(),
                )
                fileBytes[file.id] = picked.bytes
                change { it.copy(files = it.files + file) }
            } finally {
                mutableState.update { it.copy(picking = false) }
            }
        }
    }

    override fun removeFile(id: Long) {
        if (mutableState.value.saving) return
        fileBytes.remove(id)?.fill(0)
        change { state -> state.copy(files = state.files.filterNot { it.id == id }) }
    }

    // ── Generate ────────────────────────────────────────────────────────

    /** Fills [target] with what its field generates, made in Rust. */
    override fun generate(target: GeneratorTarget) {
        val generation = generationOf(target) ?: return
        generateInto(target, generation)
    }

    override fun openGeneratorOptions(target: GeneratorTarget) {
        if (!locked && generationOf(target) != null) mutableState.update { it.copy(generatorOptions = target) }
    }

    override fun closeGeneratorOptions() = mutableState.update { it.copy(generatorOptions = null) }

    /** Fills the field whose options are open with [generator]'s kind. */
    override fun generateWith(generator: FieldGenerator) {
        val target = mutableState.value.generatorOptions ?: return
        mutableState.update { it.copy(generatorOptions = null) }
        generateInto(target, FieldGeneration.Of(generator))
    }

    override fun describe(generator: FieldGenerator): String = this.generator.describe(generator)

    override fun setSshAlgorithm(algorithm: SshKeyAlgorithm) = mutableState.update { it.copy(sshAlgorithm = algorithm) }

    override fun setSshComment(comment: String) = mutableState.update { it.copy(sshComment = comment) }

    /** Generates the SSH keypair in one step: the private key, the public key and its fingerprint. */
    override fun generateSshKeypair() {
        if (mutableState.value.isSshKey) generateInto(GeneratorTarget.Field(PRIVATE_KEY_FIELD), FieldGeneration.SshKeypair)
    }

    // ── Save and leave ──────────────────────────────────────────────────

    /**
     * Queues the item in the offline outbox. The secrets are read once,
     * into the input Rust takes, and wiped from the fields once it is saved.
     * The files are attached after that, while the editor is still open.
     */
    override fun save() {
        val current = mutableState.value
        if (locked || !current.canSave || current.generating || current.picking) return
        mutableState.update { it.copy(saving = true) }
        viewModelScope.launch {
            val name = current.name.trim()
            val saved = guarded(lockEpoch, ::fail) { source.save(current.vault, edited, input(current)) }
            if (locked) return@launch
            val write = saved?.getOrNull()
            if (write == null) {
                mutableState.update { it.copy(saving = false) }
                return@launch
            }
            wipeSecrets()
            val notice = if (current.files.isEmpty()) savedNotice(name) else attachFiles(write, name, current.files)
            if (locked) return@launch
            wipeFiles()
            mutableState.update { it.copy(saving = false, attaching = false, changed = false) }
            effects.trySend(ItemEditorEffect.Saved(notice))
        }
    }

    /** The user chose to lose the changes: every secret typed is wiped. */
    override fun discard() {
        wipeSecrets()
        wipeFiles()
        mutableState.update { it.copy(changed = false) }
    }

    override fun onCleared() {
        drop()
    }

    // ── Internals ───────────────────────────────────────────────────────

    private suspend fun secretKeysOf(vault: String, type: ItemTypeInfo): Set<String> =
        source.secretKeys(vault, type.kind, type.fields.map { it.key })

    /** The type a new item starts as in a vault that defines [types]. */
    private fun startingType(types: List<ItemTypeInfo>): ItemTypeInfo =
        types.firstOrNull { it.kind == DEFAULT_KIND } ?: types.firstOrNull()
            ?: throw DernFailure.Failed("This vault defines no item types.")

    private suspend fun read() {
        val vaults = if (itemId == null) source.writableVaults() else emptyList()
        val vault = mutableState.value.vault.ifEmpty { vaults.firstOrNull()?.reference }
            ?: throw DernFailure.Failed("Create a vault first: there is none to save to.")
        val types = try {
            source.itemTypes(vault)
        } catch (e: DernFailure) {
            // An item can still be edited by its own fields; a new one needs a type.
            if (itemId == null) throw e
            emptyList()
        }
        val item = itemId?.let { source.item(vault, it) }
        edited = item?.edited()
        val kind = item?.kind ?: startingType(types).kind
        val type = types.firstOrNull { it.kind == kind }
        val stored = item?.fields.orEmpty().filterNot { it.derived }
        val secretKeys = source.secretKeys(vault, kind, (type?.fields.orEmpty().map { it.key } + stored.map { it.key }).distinct())
        if (locked) return
        val ssh = generator.sshDefaults()
        val open = type?.open == true
        val values = stored.associate { it.key to it.value }
        val fields = if (open) {
            emptyList()
        } else {
            editorFields(kind, type, stored.map { it.key }, secretKeys, isNew = item == null) { !values[it].isNullOrEmpty() }
                .map { field -> if (field.secret) field else field.copy(value = values[field.key].orEmpty()) }
        }
        fields.filter { it.secret }.forEach { field -> values[field.key]?.let { secret(SecretSlot.Field(field.key)).replace(it) } }
        val envVariables = if (open) {
            stored.map { field ->
                EnvVariable(newId(), field.key).also { secret(SecretSlot.EnvValue(it.id)).replace(field.value) }
            }.ifEmpty { listOf(EnvVariable(newId(), "")) }
        } else {
            emptyList()
        }
        val sections = item?.sections.orEmpty().map { section ->
            EditorSection(
                id = newId(),
                title = section.title,
                fields = section.fields.map { field ->
                    EditorSectionField(newId(), field.label, field.kind)
                        .also { secret(SecretSlot.SectionValue(it.id)).replace(field.value) }
                },
            )
        }
        item?.notes?.let { secret(SecretSlot.Notes).replace(it) }
        favorite = item?.favorite ?: false
        archived = item?.archived ?: false
        mutableState.value = ItemEditorUiState(
            isNew = itemId == null,
            loading = false,
            vaults = vaults,
            vault = vault,
            types = types,
            kind = kind,
            open = open,
            name = item?.name.orEmpty(),
            fields = fields,
            envVariables = envVariables,
            tags = item?.tags.orEmpty().joinToString(", "),
            notesShown = !item?.notes.isNullOrEmpty(),
            tagsShown = !item?.tags.isNullOrEmpty(),
            urls = item?.urls.orEmpty(),
            sections = sections,
            sshAlgorithm = ssh.algorithm,
            sshComment = ssh.comment.ifBlank { DEFAULT_SSH_COMMENT },
        )
    }

    /** Moves the editor to [type], carrying the values of the keys both types have. */
    private fun applyKind(type: ItemTypeInfo, secretKeys: Set<String>) {
        val current = mutableState.value
        val previous = current.fields.associateBy { it.key }
        val password = secrets[SecretSlot.Field(PASSWORD_FIELD)]
        if (passwordOffered && type.kind != current.kind && password?.isAsReplaced == true) password.clear()
        val fields = if (type.open) {
            emptyList()
        } else {
            editorFields(type.kind, type, emptyList(), secretKeys, isNew = true) { false }.map { field ->
                val before = previous[field.key] ?: return@map field
                val holdsValue = before.value.isNotEmpty() || secrets[SecretSlot.Field(field.key)]?.isEmpty == false
                when {
                    field.secret && !before.secret -> {
                        if (before.value.isNotEmpty()) secret(SecretSlot.Field(field.key)).replace(before.value)
                        field
                    }
                    !field.secret && before.secret -> field.copy(value = readString(SecretSlot.Field(field.key)))
                    field.secret -> field
                    else -> field.copy(value = before.value)
                }.let { kept -> if (holdsValue) kept.copy(tier = FieldTier.PRIMARY) else kept }
            }
        }
        val keptSecrets = fields.filter { it.secret }.mapTo(HashSet()) { SecretSlot.Field(it.key) }
        secrets.keys.filter { it is SecretSlot.Field && it !in keptSecrets }.forEach(::forget)
        val envVariables = when {
            !type.open -> {
                current.envVariables.forEach { forget(SecretSlot.EnvValue(it.id)) }
                emptyList()
            }
            current.envVariables.isEmpty() -> listOf(EnvVariable(newId(), ""))
            else -> current.envVariables
        }
        mutableState.update {
            it.copy(
                kind = type.kind,
                open = type.open,
                fields = fields,
                envVariables = envVariables,
                secondaryExpanded = false,
                tertiaryExpanded = false,
                sshFingerprint = null,
                generated = it.generated.takeIf { _ -> type.kind == current.kind },
            )
        }
    }

    private fun generationOf(target: GeneratorTarget): FieldGeneration? = when (target) {
        is GeneratorTarget.Field -> mutableState.value.fields.firstOrNull { it.key == target.key }?.generation
        is GeneratorTarget.EnvValue -> FieldGeneration.PasswordOrPassphrase
    }

    /**
     * Fills a new login's empty password with one made for it. The user has
     * not asked for it: it is no change to lose, and stays out of the
     * generator history. Without one the field is simply empty.
     */
    private suspend fun offerPassword() {
        val target = GeneratorTarget.Field(PASSWORD_FIELD)
        val slot = SecretSlot.Field(PASSWORD_FIELD)
        fun wanted(): Boolean = !locked && mutableState.value.let { it.isNew && it.kind == DEFAULT_KIND && !it.saving } &&
            generationOf(target) != null && secret(slot).isEmpty
        if (!wanted()) return
        handed?.let { chosen ->
            // The user chose this one: losing it is a change to ask about.
            handed = null
            chosen.value.use { secret(slot).replace(String(it)) }
            mutableState.update { it.copy(changed = true, generated = GeneratedValue(target, chosen.strength)) }
            return
        }
        val made = guarded(lockEpoch, {}) {
            generator.generate(FieldGeneration.PasswordOrPassphrase, domain = null, record = false)
        }?.getOrNull() ?: return
        if (!wanted()) return
        secret(slot).replace(made.value)
        passwordOffered = true
        mutableState.update { it.copy(generated = GeneratedValue(target, made.strength.level)) }
    }

    private fun generateInto(target: GeneratorTarget, generation: FieldGeneration) {
        val current = mutableState.value
        if (locked || current.loading || current.generating || current.saving) return
        mutableState.update { it.copy(generating = true) }
        viewModelScope.launch {
            try {
                val generated = guarded(lockEpoch, ::fail) {
                    if (generation == FieldGeneration.SshKeypair) {
                        generator.generateSshKey(current.sshAlgorithm, current.sshComment.trim())
                    } else {
                        generator.generate(
                            generation,
                            domain = current.website?.value?.let(::webAddress)?.ifEmpty { null } ?: current.urls.firstOrNull()?.url,
                            record = true,
                        )
                    }
                }?.getOrNull() ?: return@launch
                if (locked) return@launch
                val slot = when (target) {
                    is GeneratorTarget.Field -> SecretSlot.Field(target.key)
                    is GeneratorTarget.EnvValue -> SecretSlot.EnvValue(target.id)
                }
                secret(slot).replace(generated.value)
                if (slot == SecretSlot.Field(PASSWORD_FIELD)) passwordOffered = false
                val keypair = generation == FieldGeneration.SshKeypair && current.isSshKey &&
                    target == GeneratorTarget.Field(PRIVATE_KEY_FIELD)
                if (keypair) fillPublicKey(generated.publicValue.orEmpty())
                mutableState.update {
                    it.copy(
                        changed = true,
                        sshFingerprint = if (keypair) generated.fingerprint else it.sshFingerprint,
                        generated = if (keypair) null else GeneratedValue(target, generated.strength.level),
                    )
                }
            } finally {
                if (!locked) mutableState.update { it.copy(generating = false) }
            }
        }
    }

    /** Puts the generated public key line in its field, secret or not as Rust ruled it. */
    private fun fillPublicKey(publicKey: String) {
        val field = mutableState.value.fields.firstOrNull { it.key == PUBLIC_KEY_FIELD }
        if (field == null || field.secret) {
            secret(SecretSlot.Field(PUBLIC_KEY_FIELD)).replace(publicKey)
            if (field == null) {
                // A vault's own #SshKey may not declare it: show it so it is saved.
                mutableState.update {
                    it.copy(
                        fields = it.fields + EditorField(
                            key = PUBLIC_KEY_FIELD,
                            required = false,
                            secret = true,
                            multiline = false,
                            hint = null,
                            tier = FieldTier.PRIMARY,
                            generation = null,
                        ),
                    )
                }
            }
        } else {
            mutableState.update { state ->
                state.copy(fields = state.fields.map { if (it.key == PUBLIC_KEY_FIELD) it.copy(value = publicKey) else it })
            }
        }
    }

    /** The item as Rust takes it. The only place secret values become strings. */
    private fun input(current: ItemEditorUiState): RichItemInput {
        val allowed = current.fields.mapTo(HashSet()) { it.key }
        val fields = if (current.open) {
            current.envVariables.mapNotNull { variable ->
                val key = variable.key.trim()
                val value = readString(SecretSlot.EnvValue(variable.id))
                if (value.isEmpty()) null else ItemField(key, value, false)
            }
        } else {
            current.fields.filter { it.key in allowed }.mapNotNull { field ->
                val value = when {
                    field.secret -> readString(SecretSlot.Field(field.key))
                    field.key == current.website?.key -> webAddress(field.value)
                    else -> field.value
                }
                if (value.isEmpty()) null else ItemField(field.key, value, false)
            }
        }
        // A value without a name, label or title goes to Rust, which refuses
        // it: dropping it here would lose it without a word.
        val sections = current.sections.map { section ->
            CustomSectionEntry(
                title = section.title.trim(),
                fields = section.fields.mapNotNull { field ->
                    val value = readString(SecretSlot.SectionValue(field.id))
                    if (value.isEmpty()) null else CustomFieldEntry(field.label.trim(), value, field.kind)
                },
            )
        }.filter { it.title.isNotEmpty() || it.fields.isNotEmpty() }
        return RichItemInput(
            name = current.name.trim(),
            kind = current.kind,
            fields = fields,
            notes = readString(SecretSlot.Notes).trim().ifEmpty { null },
            tags = parseTags(current.tags),
            favorite = favorite,
            archived = archived,
            urls = current.urls,
            sections = sections,
        )
    }

    private fun readString(slot: SecretSlot): String = secrets[slot]?.read()?.use { String(it) }.orEmpty()

    private fun change(transform: (ItemEditorUiState) -> ItemEditorUiState) {
        if (locked) return
        mutableState.update { transform(it).copy(changed = true) }
    }

    private fun changeSection(sectionId: Long, transform: (EditorSection) -> EditorSection) = change { state ->
        state.copy(sections = state.sections.map { if (it.id == sectionId) transform(it) else it })
    }

    private fun forget(slot: SecretSlot) {
        secrets.remove(slot)?.clear()
    }

    private fun newId(): Long = nextId++

    private fun wipeSecrets() {
        secrets.values.forEach { it.clear() }
        secrets.clear()
    }

    private fun wipeFiles() {
        fileBytes.values.forEach { it.fill(0) }
        fileBytes.clear()
    }

    /**
     * Attaches [files] to the item [write] saved and says how it went. The
     * item is safe whatever happens here, so a failure is part of what is
     * said, not a reason to save again.
     */
    private suspend fun attachFiles(write: PendingWriteSummary, name: String, files: List<EditorFile>): String {
        mutableState.update { it.copy(attaching = true) }
        var reason: String? = null
        val onFailure = { failure: DernFailure -> reason = failure.userMessage }
        if (guarded(lockEpoch, onFailure) { source.publish(write) }?.getOrNull() != true) {
            return notAttachedNotice(name, files.map { it.name }, reason)
        }
        val missing = files.filter { file ->
            // Gone once the user stopped or Dern locked.
            val bytes = fileBytes[file.id] ?: return@filter true
            guarded(lockEpoch, onFailure) {
                source.attach(write, file.name, ItemDetailViewModel.mimeTypeOf(file.name), bytes)
            }?.isSuccess != true
        }
        return if (missing.isEmpty()) attachedNotice(name, files.size) else notAttachedNotice(name, missing.map { it.name }, reason)
    }

    private fun fail(failure: DernFailure) {
        if (!locked) effects.trySend(ItemEditorEffect.Failure(failure))
    }

    private fun drop() {
        locked = true
        handed?.value?.wipe()
        wipeSecrets()
        wipeFiles()
        mutableState.value = ItemEditorUiState(isNew = itemId == null, loading = false, unavailable = true)
    }

    companion object {
        /** What the shell says once an item is queued in the outbox. */
        fun savedNotice(name: String) = "Saved “$name” on this device. Sync pending."

        /** The most the files of one save may hold together: Dern keeps them in memory until then. */
        internal const val MAXIMUM_FILES_BYTES = DocumentIo.MAXIMUM_DOCUMENT_BYTES

        internal const val FILES_TOO_LARGE_TEXT =
            "These files are larger than 64 MB together. Save the item, then add this one to it."

        /** What the shell says once an item is published with its [files] files. */
        fun attachedNotice(name: String, files: Int) =
            "Saved “$name” with ${if (files == 1) "its file" else "its $files files"}."

        /** What the shell says when the item was saved but [files] were not attached, for [reason] if known. */
        fun notAttachedNotice(name: String, files: List<String>, reason: String?): String {
            val which = if (files.size == 1) "“${files.single()}” was not attached" else "${files.size} files were not attached"
            val why = reason?.let { " $it" } ?: " The item has not synced yet."
            return "Saved “$name”, but $which.$why Add ${if (files.size == 1) "it" else "them"} from the item."
        }

        /** Builds the editor's ViewModel for a new item in [vault] ([itemId] `null`) or for one item. */
        fun factory(
            dependencies: ItemEditorDependencies,
            vault: String?,
            itemId: String?,
            takePassword: () -> PasswordForLogin?,
        ): ViewModelProvider.Factory =
            viewModelFactory { initializer { ItemEditorViewModel(dependencies, vault, itemId, takePassword()) } }
    }
}

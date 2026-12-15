package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.navigation.LeaveGuard
import academy.rawkode.dern.ui.text.DernTextField
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

/** Texts and tags of the item editor, shared with the tests. */
object ItemEditorTexts {
    const val NEW_ITEM = "New item"
    const val EDIT_ITEM = "Edit item"
    const val SAVE = "Save"
    const val CANCEL = "Cancel"
    const val ITEM_TYPE = "Item type"
    const val NAME = "Item name *"
    const val SSH_TITLE = "SSH keypair"
    const val SSH_EXPLANATION =
        "Generate a matching OpenSSH private key and public key in one step, in Dern's core."
    const val SSH_ED25519 = "Ed25519"
    const val SSH_MLDSA = "ML-DSA-44 + Ed25519"
    const val SSH_MLDSA_EXPLANATION =
        "A post-quantum hybrid key: ML-DSA-44 and Ed25519 signatures together. " +
            "Servers need support for ssh-mldsa44-ed25519, such as the Dern agent."
    const val SSH_COMMENT = "Key comment (optional)"
    const val GENERATE_SSH = "Generate SSH keypair"
    const val ENV_TITLE = "Environment variables"
    const val ENV_KEY = "Variable"
    const val ENV_VALUE = "Secret value"
    const val ADD_VARIABLE = "Add variable"
    const val REMOVE_VARIABLE = "Remove variable"
    const val DETAILS = "Details"
    const val MORE_FIELDS = "Show more fields"
    const val LESS_COMMON_FIELDS = "Show less common fields"
    const val GENERATE = "Generate"
    const val GENERATOR_OPTIONS = "Generator options"
    const val ORGANISE = "Organise"
    const val TAGS = "Tags (comma-separated)"
    const val NOTES = "Notes"
    const val FAVOURITE = "Pin as favourite"
    const val ARCHIVE = "Archive item"
    const val URLS = "URL bindings"
    const val NO_URLS = "Add websites or androidapp:// URIs for autofill matching."
    const val ADD_URL = "Add URL"
    const val REMOVE_URL = "Remove URL"
    const val URL_FIELD = "URL or androidapp:// URI"
    const val MATCH_MODE = "Match mode"
    const val ADD = "Add"
    const val SECTIONS = "Custom sections"
    const val NO_SECTIONS = "Group extra recovery codes or details into sections."
    const val ADD_SECTION = "Add section"
    const val REMOVE_SECTION = "Remove section"
    const val SECTION_TITLE = "Section title"
    const val FIELD_LABEL = "Label"
    const val FIELD_VALUE = "Value"
    const val ADD_FIELD = "Add field"
    const val REMOVE_FIELD = "Remove field"
    const val DISCARD_TITLE = "Discard changes?"
    const val DISCARD_MESSAGE = "Your changes to this item have not been saved and will be lost."
    const val DISCARD = "Discard"
    const val KEEP_EDITING = "Keep editing"
    const val UNAVAILABLE = "This item could not be opened for editing."
    const val EDITOR_TAG = "item-editor"

    /** The title of the "Generate" options sheet for [label]. */
    fun generateTitle(label: String) = "Generate ${label.removeSuffix(" *").lowercase()}"

    /** "Match: domain". */
    fun matchMode(mode: String) = "Match: $mode"
}

/**
 * The item editor, as a screen of the session graph: a new item in
 * [vault] when [itemId] is `null`, else that item. Leaving with unsaved
 * changes, by the back gesture, the app bar's Back, a tab or Cancel, asks
 * first; a lock never asks and wipes everything typed.
 */
@Composable
fun ItemEditorRoute(
    vault: String,
    itemId: String?,
    dependencies: ItemEditorDependencies,
    navigator: ItemEditorNavigator,
    modifier: Modifier = Modifier,
) {
    val viewModel: ItemEditorViewModel = viewModel(
        key = "editor:$vault\u0000${itemId.orEmpty()}",
        factory = ItemEditorViewModel.factory(dependencies, vault, itemId),
    )
    val state by viewModel.state.collectAsState()
    LaunchedEffect(viewModel) { viewModel.load() }
    ItemEditorEffects(viewModel.effect, navigator)
    ItemEditorScreen(state = state, actions = viewModel, onClose = navigator::close, modifier = modifier)
}

/**
 * The editor for [state]. Every secret, the notes and every custom value
 * is typed into a `SecretTextField` whose keyboard neither suggests nor
 * learns; nothing secret is held in Compose state.
 */
@Composable
fun ItemEditorScreen(
    state: ItemEditorUiState,
    actions: ItemEditorActions,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val unsaved = state.changed || actions.hasUnsavedChanges
    var pendingLeave by remember { mutableStateOf<(() -> Unit)?>(null) }
    val currentClose by rememberUpdatedState(onClose)
    BackHandler(enabled = unsaved && !state.saving) { pendingLeave = { currentClose() } }
    LeaveGuard(enabled = unsaved && !state.saving) { leave -> pendingLeave = leave }

    Column(modifier.fillMaxSize().testTag(ItemEditorTexts.EDITOR_TAG)) {
        EditorHeader(state, actions, onCancel = { if (unsaved) pendingLeave = { currentClose() } else currentClose() })
        if (state.loading || state.saving || state.generating) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (state.unavailable) {
            Text(ItemEditorTexts.UNAVAILABLE, modifier = Modifier.padding(16.dp))
            return@Column
        }
        if (state.loading) return@Column
        Column(
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            TypeAndName(state, actions)
            if (state.isSshKey) SshKeypairCard(state, actions)
            if (state.open) EnvVariables(state, actions) else SpecFields(state, actions)
            Organise(state, actions)
            UrlBindings(state, actions)
            CustomSections(state, actions)
        }
    }

    if (state.addingUrl) AddUrlDialog(onAdd = actions::addUrl, onDismiss = actions::closeAddUrl)
    state.generatorOptions?.let { target -> GeneratorOptionsSheet(state, target, actions) }
    pendingLeave?.let { leave ->
        ConfirmDialog(
            title = ItemEditorTexts.DISCARD_TITLE,
            message = ItemEditorTexts.DISCARD_MESSAGE,
            confirmLabel = ItemEditorTexts.DISCARD,
            dismissLabel = ItemEditorTexts.KEEP_EDITING,
            destructive = true,
            onConfirm = {
                pendingLeave = null
                actions.discard()
                leave()
            },
            onDismissRequest = { pendingLeave = null },
        )
    }
}

@Composable
private fun EditorHeader(state: ItemEditorUiState, actions: ItemEditorActions, onCancel: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = if (state.isNew) ItemEditorTexts.NEW_ITEM else ItemEditorTexts.EDIT_ITEM,
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = onCancel) { Text(ItemEditorTexts.CANCEL) }
        Button(onClick = actions::save, enabled = state.canSave && !state.generating) { Text(ItemEditorTexts.SAVE) }
    }
}

@Composable
private fun TypeAndName(state: ItemEditorUiState, actions: ItemEditorActions) {
    var choosing by remember { mutableStateOf(false) }
    val current = state.types.firstOrNull { it.kind == state.kind }
    Text(ItemEditorTexts.ITEM_TYPE, style = MaterialTheme.typography.labelLarge)
    Box {
        OutlinedButton(
            onClick = { choosing = true },
            enabled = state.isNew && state.types.size > 1,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = typeLabel(state.kind, current?.description),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        DernDropdownMenu(expanded = choosing, onDismissRequest = { choosing = false }) {
            state.types.forEach { type ->
                DropdownMenuItem(
                    text = { Text(typeLabel(type.kind, type.description), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    onClick = {
                        choosing = false
                        actions.selectKind(type.kind)
                    },
                )
            }
        }
    }
    DernTextField(
        value = state.name,
        onValueChange = actions::setName,
        label = ItemEditorTexts.NAME,
        modifier = Modifier.fillMaxWidth(),
    )
}

private fun typeLabel(kind: String, description: String?): String {
    val name = kind.removePrefix("#")
    return if (description.isNullOrBlank()) name else "$name · $description"
}

@Composable
private fun SshKeypairCard(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.SSH_TITLE)
    Text(ItemEditorTexts.SSH_EXPLANATION, style = MaterialTheme.typography.bodySmall)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(
            selected = state.sshAlgorithm == SshKeyAlgorithm.ED25519,
            onClick = { actions.setSshAlgorithm(SshKeyAlgorithm.ED25519) },
            label = { Text(ItemEditorTexts.SSH_ED25519) },
        )
        FilterChip(
            selected = state.sshAlgorithm == SshKeyAlgorithm.MLDSA44_ED25519,
            onClick = { actions.setSshAlgorithm(SshKeyAlgorithm.MLDSA44_ED25519) },
            label = { Text(ItemEditorTexts.SSH_MLDSA) },
        )
    }
    if (state.sshAlgorithm == SshKeyAlgorithm.MLDSA44_ED25519) {
        Text(ItemEditorTexts.SSH_MLDSA_EXPLANATION, style = MaterialTheme.typography.bodySmall)
    }
    TechnicalTextField(
        value = state.sshComment,
        onValueChange = actions::setSshComment,
        label = ItemEditorTexts.SSH_COMMENT,
        modifier = Modifier.fillMaxWidth(),
    )
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Button(onClick = actions::generateSshKeypair, enabled = !state.generating && !state.saving) {
            Text(ItemEditorTexts.GENERATE_SSH)
        }
        state.sshFingerprint?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
    }
}

@Composable
private fun EnvVariables(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.ENV_TITLE)
    state.envVariables.forEach { variable ->
        key(variable.id) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                // The key's keyboard does not learn it either (Flutter 20db3237c).
                TechnicalTextField(
                    value = variable.key,
                    onValueChange = { actions.setEnvKey(variable.id, it) },
                    label = ItemEditorTexts.ENV_KEY,
                    noLearning = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                SecretTextField(
                    state = actions.secret(SecretSlot.EnvValue(variable.id)),
                    label = ItemEditorTexts.ENV_VALUE,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row {
                    GenerateButtons(GeneratorTarget.EnvValue(variable.id), state, actions)
                    if (state.envVariables.size > 1) {
                        TextButton(onClick = { actions.removeEnvVariable(variable.id) }) { Text(ItemEditorTexts.REMOVE_VARIABLE) }
                    }
                }
            }
        }
    }
    OutlinedButton(onClick = actions::addEnvVariable) { Text(ItemEditorTexts.ADD_VARIABLE) }
}

@Composable
private fun SpecFields(state: ItemEditorUiState, actions: ItemEditorActions) {
    val primary = state.fields.filter { it.tier == FieldTier.PRIMARY }
    val secondary = state.fields.filter { it.tier == FieldTier.SECONDARY }
    val tertiary = state.fields.filter { it.tier == FieldTier.TERTIARY }
    if (primary.isNotEmpty()) {
        SectionTitle(ItemEditorTexts.DETAILS)
        primary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    }
    if (secondary.isNotEmpty()) {
        TextButton(onClick = actions::toggleSecondary) { Text("${ItemEditorTexts.MORE_FIELDS} (${secondary.size})") }
        if (state.secondaryExpanded) secondary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    }
    if (tertiary.isNotEmpty() && (state.secondaryExpanded || secondary.isEmpty())) {
        TextButton(onClick = actions::toggleTertiary) { Text("${ItemEditorTexts.LESS_COMMON_FIELDS} (${tertiary.size})") }
        if (state.tertiaryExpanded) tertiary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    }
}

@Composable
private fun EditorFieldRow(field: EditorField, state: ItemEditorUiState, actions: ItemEditorActions) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        val modifier = Modifier.fillMaxWidth()
        when {
            field.secret -> SecretTextField(
                state = actions.secret(SecretSlot.Field(field.key)),
                label = field.label,
                multiline = field.multiline,
                supportingText = field.hint,
                modifier = modifier,
            )
            field.input == EditorInput.Text -> DernTextField(
                value = field.value,
                onValueChange = { actions.setFieldValue(field.key, it) },
                label = field.label,
                singleLine = !field.multiline,
                supportingText = field.hint,
                modifier = modifier,
            )
            else -> TechnicalTextField(
                value = field.value,
                onValueChange = { actions.setFieldValue(field.key, it) },
                label = field.label,
                keyboardType = when (field.input) {
                    EditorInput.Url -> KeyboardType.Uri
                    EditorInput.Email -> KeyboardType.Email
                    EditorInput.Number -> KeyboardType.Number
                    else -> KeyboardType.Ascii
                },
                supportingText = field.hint,
                modifier = modifier,
            )
        }
        if (field.generation != null) GenerateButtons(GeneratorTarget.Field(field.key), state, actions)
    }
}

@Composable
private fun GenerateButtons(target: GeneratorTarget, state: ItemEditorUiState, actions: ItemEditorActions) {
    val idle = !state.generating && !state.saving
    Row(verticalAlignment = Alignment.CenterVertically) {
        TextButton(onClick = { actions.generate(target) }, enabled = idle) { Text(ItemEditorTexts.GENERATE) }
        // An SSH keypair has one kind: the card above picks its algorithm.
        val keypair = target is GeneratorTarget.Field &&
            state.fields.firstOrNull { it.key == target.key }?.generation == FieldGeneration.SshKeypair
        if (!keypair) {
            IconButton(onClick = { actions.openGeneratorOptions(target) }, enabled = idle) {
                Icon(Icons.Filled.MoreVert, contentDescription = ItemEditorTexts.GENERATOR_OPTIONS)
            }
        }
    }
}

@Composable
private fun Organise(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.ORGANISE)
    DernTextField(
        value = state.tags,
        onValueChange = actions::setTags,
        label = ItemEditorTexts.TAGS,
        modifier = Modifier.fillMaxWidth(),
    )
    SecretTextField(
        state = actions.secret(SecretSlot.Notes),
        label = ItemEditorTexts.NOTES,
        multiline = true,
        modifier = Modifier.fillMaxWidth(),
    )
    SwitchRow(ItemEditorTexts.FAVOURITE, state.favorite, actions::setFavorite)
    SwitchRow(ItemEditorTexts.ARCHIVE, state.archived, actions::setArchived)
}

@Composable
private fun SwitchRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().clickable { onChange(!checked) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = onChange)
    }
}

@Composable
private fun UrlBindings(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.URLS)
    if (state.urls.isEmpty()) Text(ItemEditorTexts.NO_URLS, style = MaterialTheme.typography.bodySmall)
    state.urls.forEachIndexed { index, binding ->
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(binding.url, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(ItemEditorTexts.matchMode(binding.mode), style = MaterialTheme.typography.bodySmall)
            }
            IconButton(onClick = { actions.removeUrl(index) }) {
                Icon(Icons.Filled.Close, contentDescription = ItemEditorTexts.REMOVE_URL)
            }
        }
    }
    OutlinedButton(onClick = actions::openAddUrl) { Text(ItemEditorTexts.ADD_URL) }
}

@Composable
private fun CustomSections(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.SECTIONS)
    if (state.sections.isEmpty()) Text(ItemEditorTexts.NO_SECTIONS, style = MaterialTheme.typography.bodySmall)
    state.sections.forEach { section ->
        key(section.id) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                HorizontalDivider()
                Row(verticalAlignment = Alignment.CenterVertically) {
                    DernTextField(
                        value = section.title,
                        onValueChange = { actions.setSectionTitle(section.id, it) },
                        label = ItemEditorTexts.SECTION_TITLE,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { actions.removeSection(section.id) }) { Text(ItemEditorTexts.REMOVE_SECTION) }
                }
                section.fields.forEach { field -> key(field.id) { CustomFieldRow(section, field, actions) } }
                TextButton(onClick = { actions.addSectionField(section.id) }) { Text(ItemEditorTexts.ADD_FIELD) }
            }
        }
    }
    OutlinedButton(onClick = actions::addSection) { Text(ItemEditorTexts.ADD_SECTION) }
}

@Composable
private fun CustomFieldRow(section: EditorSection, field: EditorSectionField, actions: ItemEditorActions) {
    var choosingKind by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        DernTextField(
            value = field.label,
            onValueChange = { actions.setSectionFieldLabel(section.id, field.id, it) },
            label = ItemEditorTexts.FIELD_LABEL,
            modifier = Modifier.fillMaxWidth(),
        )
        // Every custom value is an open value, secret by Rust's rules (S16).
        SecretTextField(
            state = actions.secret(SecretSlot.SectionValue(field.id)),
            label = ItemEditorTexts.FIELD_VALUE,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box {
                TextButton(onClick = { choosingKind = true }) { Text(customKindLabel(field.kind)) }
                DernDropdownMenu(expanded = choosingKind, onDismissRequest = { choosingKind = false }) {
                    CUSTOM_FIELD_KINDS.forEach { kind ->
                        DropdownMenuItem(
                            text = { Text(customKindLabel(kind)) },
                            onClick = {
                                choosingKind = false
                                actions.setSectionFieldKind(section.id, field.id, kind)
                            },
                        )
                    }
                }
            }
            if (section.fields.size > 1) {
                TextButton(onClick = { actions.removeSectionField(section.id, field.id) }) {
                    Text(ItemEditorTexts.REMOVE_FIELD)
                }
            }
        }
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(text, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 8.dp))
}

/** Binds a web address or an `androidapp://` URI, with the match mode autofill uses. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AddUrlDialog(onAdd: (String, String) -> Unit, onDismiss: () -> Unit) {
    var url by remember { mutableStateOf("") }
    var mode by remember { mutableStateOf(URL_MATCH_MODES.first()) }
    DernAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(ItemEditorTexts.ADD_URL) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                TechnicalTextField(
                    value = url,
                    onValueChange = { url = it },
                    label = ItemEditorTexts.URL_FIELD,
                    keyboardType = KeyboardType.Uri,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(ItemEditorTexts.MATCH_MODE, style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    URL_MATCH_MODES.forEach { option ->
                        FilterChip(selected = mode == option, onClick = { mode = option }, label = { Text(option) })
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { onAdd(url, mode) }, enabled = url.isNotBlank()) { Text(ItemEditorTexts.ADD) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(ItemEditorTexts.CANCEL) } },
    )
}

/** The kinds "Generate" can make for one field, each with the generator's saved options. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun GeneratorOptionsSheet(state: ItemEditorUiState, target: GeneratorTarget, actions: ItemEditorActions) {
    val label = when (target) {
        is GeneratorTarget.Field -> state.fields.firstOrNull { it.key == target.key }?.label ?: target.key
        is GeneratorTarget.EnvValue -> ItemEditorTexts.ENV_VALUE
    }
    DernBottomSheet(onDismissRequest = actions::closeGeneratorOptions) {
        Text(
            ItemEditorTexts.generateTitle(label),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
        )
        FieldGenerator.entries.forEach { generator ->
            Column(
                Modifier
                    .fillMaxWidth()
                    .clickable { actions.generateWith(generator) }
                    .padding(horizontal = 24.dp, vertical = 12.dp),
            ) {
                Text(generator.label)
                Text(actions.describe(generator), style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

@Composable
internal fun ItemEditorEffects(effect: Flow<ItemEditorEffect>, navigator: ItemEditorNavigator) {
    val snackbars = LocalSnackbarHostState.current
    val currentNavigator by rememberUpdatedState(navigator)
    LaunchedEffect(effect, snackbars) {
        fun show(text: String) {
            if (snackbars != null) launch { snackbars.showSnackbar(text) }
        }
        effect.collect { event ->
            when (event) {
                is ItemEditorEffect.Saved -> currentNavigator.saved(event.notice)
                is ItemEditorEffect.Failure -> when (val failure = event.failure) {
                    is DernFailure.Locked -> Unit
                    is DernFailure.SessionExpired -> {
                        currentNavigator.onSessionExpired()
                        show(failure.userMessage)
                    }
                    else -> show(failure.userMessage)
                }
            }
        }
    }
}

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.components.DernChip
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.StrengthBar
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.ItemKindTile
import academy.rawkode.dern.ui.icons.itemKindIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import academy.rawkode.dern.ui.navigation.LeaveGuard
import academy.rawkode.dern.ui.text.DernTextField
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedCard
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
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
    const val NAME = "Name"
    const val VAULT = "Vault"
    const val PASSWORD_MADE = "Password, made for you"
    const val SSH_TITLE = "Key pair"
    const val SSH_EXPLANATION =
        "Generates a matching private and public key in one step."
    const val SSH_ED25519 = "Ed25519"
    const val SSH_MLDSA = "ML-DSA-44 + Ed25519"
    const val SSH_MLDSA_EXPLANATION =
        "A post-quantum hybrid key: ML-DSA-44 and Ed25519 signatures together. " +
            "Servers need support for ssh-mldsa44-ed25519, such as the Dern agent."
    const val SSH_COMMENT = "Key comment (optional)"
    const val GENERATE_SSH = "Generate key pair"
    const val ENV_TITLE = "Environment variables"
    const val ENV_KEY = "Variable"
    const val ENV_VALUE = "Secret value"
    const val ADD_VARIABLE = "Add variable"
    const val REMOVE_VARIABLE = "Remove variable"
    const val MORE_FIELDS = "Show more fields"
    const val LESS_COMMON_FIELDS = "Show rarely used fields"
    const val GENERATE = "Generate"
    const val GENERATOR_OPTIONS = "Generator options"
    const val ADD_MORE = "Add to this item"
    const val ADD_TOTP = "One-time code"
    const val ADD_TAGS = "Tags"
    const val TAGS = "Tags, separated by commas"
    const val NOTES = "Notes"
    const val URLS = "Websites and apps"
    const val ADD_URL = "Website or app"
    const val REMOVE_URL = "Remove"
    const val URL_FIELD = "URL or androidapp:// URI"
    const val MATCH_MODE = "Fill in on"
    const val ADD = "Add"
    const val SECTIONS = "Extra details"
    const val ADD_SECTION = "Add section"
    const val REMOVE_SECTION = "Remove section"
    const val SECTION_TITLE = "Section title"
    const val FIELD_LABEL = "Label"
    const val FIELD_VALUE = "Value"
    const val ADD_FIELD = "Field"
    const val ADD_SECTION_FIELD = "Add field"
    const val REMOVE_FIELD = "Remove field"
    const val ADD_FILE = "File"
    const val FILES = "Files"
    const val REMOVE_FILE = "Remove file"
    const val ATTACHING = "Saved. Attaching files…"
    const val STOP_TITLE = "Stop attaching files?"
    const val STOP_MESSAGE = "The item is saved. Files that are not attached yet will be left out."
    const val STOP = "Stop"
    const val KEEP_WAITING = "Keep waiting"
    const val DISCARD_TITLE = "Discard changes?"
    const val DISCARD_MESSAGE = "Your changes to this item have not been saved and will be lost."
    const val DISCARD = "Discard"
    const val KEEP_EDITING = "Keep editing"
    const val UNAVAILABLE = "This item could not be opened for editing."
    const val EDITOR_TAG = "item-editor"

    /** The title of the "Generate" options sheet for [label]. */
    fun generateTitle(label: String) = "Generate ${label.removeSuffix(" *").lowercase()}"

}

/**
 * The item editor, as a screen of the session graph: a new item in
 * [vault], or in the first vault that takes one, when [itemId] is `null`,
 * else that item. A new login starts with the password [takePassword] hands
 * over, if any. Leaving with unsaved
 * changes, by the back gesture, the app bar's Close or a tab, asks first; a lock never asks and wipes everything typed.
 */
@Composable
fun ItemEditorRoute(
    vault: String?,
    itemId: String?,
    dependencies: ItemEditorDependencies,
    navigator: ItemEditorNavigator,
    modifier: Modifier = Modifier,
    takePassword: () -> PasswordForLogin? = { null },
) {
    val viewModel: ItemEditorViewModel = viewModel(
        key = "editor:${vault.orEmpty()}\u0000${itemId.orEmpty()}",
        factory = ItemEditorViewModel.factory(dependencies, vault, itemId, takePassword),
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
    // A save is not interrupted; attaching files after it can be, if the user says so.
    val held = state.saving && !state.attaching
    val currentHeld by rememberUpdatedState(held)
    val currentClose by rememberUpdatedState(onClose)
    BackHandler(enabled = unsaved && !held) { pendingLeave = { currentClose() } }
    LeaveGuard(enabled = { actions.hasUnsavedChanges && !currentHeld }) { leave -> pendingLeave = leave }

    Column(modifier.fillMaxSize().testTag(ItemEditorTexts.EDITOR_TAG)) {
        EditorHeader(state, actions)
        Box(Modifier.fillMaxWidth().height(4.dp)) {
            if (state.loading || state.saving || state.generating) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (state.unavailable) {
            EmptyState(icon = DernIcons.Error, title = ItemEditorTexts.UNAVAILABLE)
            return@Column
        }
        if (state.loading) return@Column
        if (state.attaching) {
            EmptyState(icon = DernIcons.Attachment, title = ItemEditorTexts.ATTACHING)
            return@Column
        }
        Column(
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TypeAndVault(state, actions)
            state.website?.let { EditorFieldRow(it, state, actions) }
            NameField(state, actions)
            if (state.isSshKey) SshKeypairCard(state, actions)
            if (state.open) EnvVariables(state, actions) else SpecFields(state, actions)
            UrlBindings(state, actions)
            CustomSections(state, actions)
            NotesAndTags(state, actions)
            Files(state, actions)
            AddMore(state, actions)
        }
    }

    if (state.addingUrl) AddUrlDialog(onAdd = actions::addUrl, onDismiss = actions::closeAddUrl)
    state.generatorOptions?.let { target -> GeneratorOptionsSheet(state, target, actions) }
    pendingLeave?.let { leave ->
        ConfirmDialog(
            title = if (state.attaching) ItemEditorTexts.STOP_TITLE else ItemEditorTexts.DISCARD_TITLE,
            message = if (state.attaching) ItemEditorTexts.STOP_MESSAGE else ItemEditorTexts.DISCARD_MESSAGE,
            confirmLabel = if (state.attaching) ItemEditorTexts.STOP else ItemEditorTexts.DISCARD,
            dismissLabel = if (state.attaching) ItemEditorTexts.KEEP_WAITING else ItemEditorTexts.KEEP_EDITING,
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
private fun EditorHeader(state: ItemEditorUiState, actions: ItemEditorActions) {
    val current by rememberUpdatedState(state)
    ScreenBar(if (state.isNew) ItemEditorTexts.NEW_ITEM else ItemEditorTexts.EDIT_ITEM, task = true) {
        Button(
            onClick = actions::save,
            enabled = current.canSave && !current.generating && !current.picking,
            modifier = Modifier.padding(end = 12.dp).heightIn(min = 48.dp),
        ) { Text(ItemEditorTexts.SAVE) }
    }
}

/** What a new item is and where it goes, as two chips. An item keeps both, so it shows neither. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TypeAndVault(state: ItemEditorUiState, actions: ItemEditorActions) {
    if (!state.isNew || state.kind.isEmpty()) return
    var choosingKind by remember { mutableStateOf(false) }
    var choosingVault by remember { mutableStateOf(false) }
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ChoiceChip(
            label = itemKindLabel(state.kind),
            icon = itemKindIcon(state.kind),
            choice = ItemEditorTexts.ITEM_TYPE,
            selected = true,
            onClick = if (state.types.size > 1) ({ choosingKind = true }) else null,
        )
        state.vaults.firstOrNull { it.reference == state.vault }?.let { vault ->
            Box {
                ChoiceChip(
                    label = vault.name,
                    icon = DernIcons.Folder,
                    choice = ItemEditorTexts.VAULT,
                    selected = false,
                    onClick = if (state.vaults.size > 1) ({ choosingVault = true }) else null,
                )
                DernDropdownMenu(expanded = choosingVault, onDismissRequest = { choosingVault = false }) {
                    state.vaults.forEach { option ->
                        DropdownMenuItem(
                            text = { Text(option.name) },
                            trailingIcon = {
                                if (option.reference == state.vault) Icon(DernIcons.Check, contentDescription = null)
                            },
                            onClick = {
                                choosingVault = false
                                actions.selectVault(option.reference)
                            },
                        )
                    }
                }
            }
        }
    }
    if (choosingKind) {
        KindSheet(
            state,
            onChoose = { kind ->
                choosingKind = false
                actions.selectKind(kind)
            },
            onDismiss = { choosingKind = false },
        )
    }
}

/** A chip that shows a [choice] made and, with [onClick], opens the others. */
@Composable
private fun ChoiceChip(label: String, icon: ImageVector, choice: String, selected: Boolean, onClick: (() -> Unit)?) {
    DernChip(
        label = label,
        selected = selected,
        onClick = { onClick?.invoke() },
        leading = { Icon(icon, contentDescription = choice, modifier = Modifier.size(18.dp)) },
        trailing = if (onClick == null) {
            null
        } else {
            { Icon(DernIcons.ExpandMore, contentDescription = null, modifier = Modifier.size(18.dp)) }
        },
    )
}

@Composable
private fun NameField(state: ItemEditorUiState, actions: ItemEditorActions) {
    DernTextField(
        value = state.name,
        onValueChange = actions::setName,
        label = ItemEditorTexts.NAME,
        trailing = if (state.name.isBlank()) {
            null
        } else {
            { ItemIcon(title = state.name, kind = state.kind, size = 36.dp, modifier = Modifier.padding(end = 6.dp)) }
        },
        modifier = Modifier.fillMaxWidth(),
    )
}

/** The types the vault defines, to choose a new item's from. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun KindSheet(state: ItemEditorUiState, onChoose: (String) -> Unit, onDismiss: () -> Unit) {
    DernBottomSheet(onDismissRequest = onDismiss) {
        LazyColumn(
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
        ) {
            item { SectionHeader(ItemEditorTexts.ITEM_TYPE) }
            itemsIndexed(state.types, key = { _, it -> it.kind }) { index, type ->
                DernRow(
                    title = itemKindLabel(type.kind),
                    subtitle = type.description.ifBlank { null },
                    shape = groupShape(index, state.types.size),
                    selected = type.kind == state.kind,
                    onClick = { onChoose(type.kind) },
                    leading = { ItemKindTile(type.kind) },
                )
            }
        }
    }
}

@Composable
private fun SshKeypairCard(state: ItemEditorUiState, actions: ItemEditorActions) {
    SectionTitle(ItemEditorTexts.SSH_TITLE)
    Explanation(ItemEditorTexts.SSH_EXPLANATION)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        DernChip(
            label = ItemEditorTexts.SSH_ED25519,
            selected = state.sshAlgorithm == SshKeyAlgorithm.ED25519,
            onClick = { actions.setSshAlgorithm(SshKeyAlgorithm.ED25519) },
        )
        DernChip(
            label = ItemEditorTexts.SSH_MLDSA,
            selected = state.sshAlgorithm == SshKeyAlgorithm.MLDSA44_ED25519,
            onClick = { actions.setSshAlgorithm(SshKeyAlgorithm.MLDSA44_ED25519) },
        )
    }
    if (state.sshAlgorithm == SshKeyAlgorithm.MLDSA44_ED25519) {
        Explanation(ItemEditorTexts.SSH_MLDSA_EXPLANATION)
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
                GeneratedSecretField(
                    target = GeneratorTarget.EnvValue(variable.id),
                    slot = SecretSlot.EnvValue(variable.id),
                    label = ItemEditorTexts.ENV_VALUE,
                    generation = FieldGeneration.PasswordOrPassphrase,
                    state = state,
                    actions = actions,
                )
                if (state.envVariables.size > 1) {
                    TextButton(onClick = { actions.removeEnvVariable(variable.id) }) { Text(ItemEditorTexts.REMOVE_VARIABLE) }
                }
            }
        }
    }
    AddButton(ItemEditorTexts.ADD_VARIABLE, actions::addEnvVariable)
}

@Composable
private fun SpecFields(state: ItemEditorUiState, actions: ItemEditorActions) {
    // The site stands above the name, and a one-time code is added below.
    val fields = state.fields.filterNot { it.key == state.website?.key || (state.canAddTotp && it.key == TOTP_FIELD) }
    val primary = fields.filter { it.tier == FieldTier.PRIMARY }
    val secondary = fields.filter { it.tier == FieldTier.SECONDARY }
    val tertiary = fields.filter { it.tier == FieldTier.TERTIARY }
    primary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    if (secondary.isNotEmpty()) {
        TextButton(onClick = actions::toggleSecondary, contentPadding = PaddingValues(horizontal = 4.dp)) {
            Text("${ItemEditorTexts.MORE_FIELDS} (${secondary.size})")
        }
        if (state.secondaryExpanded) secondary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    }
    if (tertiary.isNotEmpty() && (state.secondaryExpanded || secondary.isEmpty())) {
        TextButton(onClick = actions::toggleTertiary, contentPadding = PaddingValues(horizontal = 4.dp)) {
            Text("${ItemEditorTexts.LESS_COMMON_FIELDS} (${tertiary.size})")
        }
        if (state.tertiaryExpanded) tertiary.forEach { field -> key(field.key) { EditorFieldRow(field, state, actions) } }
    }
}

@Composable
private fun EditorFieldRow(field: EditorField, state: ItemEditorUiState, actions: ItemEditorActions) {
    val modifier = Modifier.fillMaxWidth()
    when {
        field.secret -> GeneratedSecretField(
            target = GeneratorTarget.Field(field.key),
            slot = SecretSlot.Field(field.key),
            label = field.label,
            generation = field.generation,
            state = state,
            actions = actions,
            multiline = field.multiline,
            supportingText = field.hint,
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
                EditorInput.Phone -> KeyboardType.Phone
                EditorInput.Number -> KeyboardType.Number
                else -> KeyboardType.Ascii
            },
            // The site needs no hint: its scheme is added for the user.
            supportingText = field.hint.takeIf { field.key != state.website?.key },
            modifier = modifier,
        )
    }
}

/**
 * A secret's field, with "Generate" and its options inside it when
 * [generation] says what it makes. While it holds what Dern made, it shows
 * how strong that is, and typing replaces it.
 */
@Composable
private fun GeneratedSecretField(
    target: GeneratorTarget,
    slot: SecretSlot,
    label: String,
    generation: FieldGeneration?,
    state: ItemEditorUiState,
    actions: ItemEditorActions,
    multiline: Boolean = false,
    supportingText: String? = null,
) {
    val secret = actions.secret(slot)
    val made = state.generated?.takeIf { it.target == target && secret.isAsReplaced }
    val idle = !state.generating && !state.saving
    SecretTextField(
        state = secret,
        label = if (made != null && target == GeneratorTarget.Field(PASSWORD_FIELD)) ItemEditorTexts.PASSWORD_MADE else label,
        multiline = multiline,
        supportingText = supportingText,
        selectOnFocus = made != null,
        actions = generation?.let {
            {
                // An SSH keypair has one kind: the card above picks its algorithm.
                if (it != FieldGeneration.SshKeypair) {
                    IconButton(onClick = { actions.openGeneratorOptions(target) }, enabled = idle) {
                        Icon(DernIcons.Tune, contentDescription = ItemEditorTexts.GENERATOR_OPTIONS)
                    }
                }
                IconButton(onClick = { actions.generate(target) }, enabled = idle) {
                    Icon(
                        DernIcons.Autorenew,
                        contentDescription = ItemEditorTexts.GENERATE,
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        },
        below = made?.let { { StrengthBar(it.strength, Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp)) } },
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun NotesAndTags(state: ItemEditorUiState, actions: ItemEditorActions) {
    if (state.notesShown) {
        SecretTextField(
            state = actions.secret(SecretSlot.Notes),
            label = ItemEditorTexts.NOTES,
            multiline = true,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    if (state.tagsShown) {
        DernTextField(
            value = state.tags,
            onValueChange = actions::setTags,
            label = ItemEditorTexts.TAGS,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

/** The files the save will attach. */
@Composable
private fun Files(state: ItemEditorUiState, actions: ItemEditorActions) {
    if (state.files.isEmpty()) return
    SectionTitle(ItemEditorTexts.FILES)
    DernGroup {
        state.files.forEach { file ->
            DernRow(
                title = file.name,
                subtitle = ItemDetailTexts.size(file.sizeBytes),
                leading = { RowIcon(DernIcons.Attachment) },
                action = {
                    IconButton(onClick = { actions.removeFile(file.id) }) {
                        Icon(DernIcons.Close, contentDescription = ItemEditorTexts.REMOVE_FILE)
                    }
                },
            )
        }
    }
}

/** What an item can hold besides, each part shown once it is added. */
@Composable
private fun AddMore(state: ItemEditorUiState, actions: ItemEditorActions) {
    val parts = buildList<Triple<ImageVector, String, () -> Unit>> {
        if (state.canAddTotp) add(Triple(DernIcons.QrCode, ItemEditorTexts.ADD_TOTP) { actions.showField(TOTP_FIELD) })
        add(Triple(DernIcons.Text, ItemEditorTexts.ADD_FIELD, actions::addField))
        add(Triple(DernIcons.Attachment, ItemEditorTexts.ADD_FILE, actions::pickFile))
        add(Triple(DernIcons.Web, ItemEditorTexts.ADD_URL, actions::openAddUrl))
        if (!state.notesShown) add(Triple(DernIcons.Note, ItemEditorTexts.NOTES, actions::showNotes))
        if (!state.tagsShown) add(Triple(DernIcons.Label, ItemEditorTexts.ADD_TAGS, actions::showTags))
    }
    SectionTitle(ItemEditorTexts.ADD_MORE)
    parts.chunked(TILES_IN_A_ROW).forEach { row ->
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            row.forEach { (icon, label, add) -> AddTile(icon, label, add, Modifier.weight(1f)) }
            repeat(TILES_IN_A_ROW - row.size) { Spacer(Modifier.weight(1f)) }
        }
    }
}

private const val TILES_IN_A_ROW = 3

@Composable
private fun AddTile(icon: ImageVector, label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    OutlinedCard(onClick = onClick, shape = RoundedCornerShape(DernRadius.Field), modifier = modifier) {
        Column(
            modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 10.dp, vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
        ) {
            Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(20.dp))
            Text(label, style = MaterialTheme.typography.labelLarge, textAlign = TextAlign.Center)
        }
    }
}

@Composable
private fun UrlBindings(state: ItemEditorUiState, actions: ItemEditorActions) {
    if (state.urls.isEmpty()) return
    SectionTitle(ItemEditorTexts.URLS)
    DernGroup {
        state.urls.forEachIndexed { index, binding ->
            val app = namedApp(binding.url)
            DernRow(
                title = app?.packageName ?: binding.url,
                subtitle = app?.note(binding.mode) ?: matchModeLabel(binding.mode),
                action = {
                    IconButton(onClick = { actions.removeUrl(index) }) {
                        Icon(DernIcons.Close, contentDescription = ItemEditorTexts.REMOVE_URL)
                    }
                },
            )
        }
    }
}

@Composable
private fun CustomSections(state: ItemEditorUiState, actions: ItemEditorActions) {
    val sections = state.sections.filterNot { isInternalSection(it.title) }
    if (sections.isEmpty()) return
    SectionTitle(ItemEditorTexts.SECTIONS)
    sections.forEach { section ->
        key(section.id) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    DernTextField(
                        value = section.title,
                        onValueChange = { actions.setSectionTitle(section.id, it) },
                        label = ItemEditorTexts.SECTION_TITLE,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = { actions.removeSection(section.id) }) {
                        Icon(DernIcons.Delete, contentDescription = ItemEditorTexts.REMOVE_SECTION)
                    }
                }
                section.fields.forEach { field -> key(field.id) { CustomFieldRow(section, field, actions) } }
                // One section's field is the "Field" tile below.
                if (sections.size > 1) {
                    TextButton(onClick = { actions.addSectionField(section.id) }) {
                        Icon(DernIcons.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                        Text(ItemEditorTexts.ADD_SECTION_FIELD, modifier = Modifier.padding(start = 8.dp))
                    }
                }
            }
        }
    }
    AddButton(ItemEditorTexts.ADD_SECTION, actions::addSection)
}

@Composable
private fun CustomFieldRow(section: EditorSection, field: EditorSectionField, actions: ItemEditorActions) {
    var choosingKind by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        DernTextField(
            value = field.label,
            onValueChange = { actions.setSectionFieldLabel(section.id, field.id, it) },
            label = ItemEditorTexts.FIELD_LABEL,
            modifier = Modifier.fillMaxWidth(),
        )
        // Typed as a secret whatever its kind, which the user can still change.
        SecretTextField(
            state = actions.secret(SecretSlot.SectionValue(field.id)),
            label = ItemEditorTexts.FIELD_VALUE,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box {
                DernChip(
                    label = customKindLabel(field.kind),
                    selected = false,
                    onClick = { choosingKind = true },
                    trailing = {
                        Icon(DernIcons.ExpandMore, contentDescription = null, modifier = Modifier.size(18.dp))
                    },
                )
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
            Spacer(Modifier.weight(1f))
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
    SectionHeader(text, Modifier.padding(top = 8.dp))
}

@Composable
private fun Explanation(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 4.dp),
    )
}

@Composable
private fun AddButton(label: String, onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick) {
        Icon(DernIcons.Add, contentDescription = null, modifier = Modifier.size(18.dp))
        Text(label, modifier = Modifier.padding(start = 8.dp))
    }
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
                        DernChip(label = matchModeLabel(option), selected = mode == option, onClick = { mode = option })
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
        DernGroup(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
            FieldGenerator.entries.forEach { generator ->
                DernRow(
                    title = generator.label,
                    subtitle = actions.describe(generator),
                    onClick = { actions.generateWith(generator) },
                )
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

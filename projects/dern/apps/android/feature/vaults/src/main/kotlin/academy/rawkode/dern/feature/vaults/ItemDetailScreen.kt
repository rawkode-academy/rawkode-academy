package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

/** Texts and tags of the item detail, shared with the tests. */
object ItemDetailTexts {
    const val EDIT = "Edit"
    const val MORE = "More"
    const val HISTORY = "Version history"
    const val ARCHIVE = "Archive"
    const val UNARCHIVE = "Unarchive"
    const val ADD_ATTACHMENT = "Add attachment"
    const val MOVE_TO_TRASH = "Move to Trash"
    const val ADD_FAVOURITE = "Add to favourites"
    const val REMOVE_FAVOURITE = "Remove from favourites"
    const val ROTATION_WARNING =
        "Someone who could read this item lost access. Change these secrets where they are used."
    const val MORE_FIELDS = "Show more fields"
    const val LESS_COMMON_FIELDS = "Show less common fields"
    const val URLS = "Websites and apps"
    const val NOTES = "Notes"
    const val TAGS = "Tags"
    const val ATTACHMENTS = "Attachments"
    const val NO_ATTACHMENTS = "No attachments."
    const val SAVE_TO_FILE = "Save to file"
    const val DELETE = "Delete"
    const val COPY = "Copy"
    const val COPY_CODE = "Copy code"
    const val INVALID_TOTP = "This one-time password secret is not valid."
    const val SET_DEFAULT_CONTACT_CARD = "Set as default contact card"
    const val DEFAULT_CONTACT_CARD = "Your default contact card"
    const val SYNC_FROM_CONTACT = "Sync from system contact"
    const val TRASH_TITLE = "Move to Trash?"
    const val DOWNLOAD_TITLE = "Save unencrypted?"
    const val SAVE = "Save"
    const val DELETE_ATTACHMENT_TITLE = "Delete attachment?"
    const val NOT_FOUND = "This item could not be opened."
    const val UNUSABLE_SSH_KEY =
        "This key was never usable: its private key does not match its public key, so nothing can sign with it. " +
            "Generate a new key, then replace the public key on your servers."
    const val NEW_SSH_KEY = "Generate a new key"
    const val NEW_SSH_KEY_TITLE = "Replace this key pair?"
    const val NEW_SSH_KEY_MESSAGE =
        "Dern generates a new key pair and saves it in this item. The old keys stay in the version history. " +
            "Servers that have the old public key will not accept the new key until you add its public key there."
    const val GENERATE = "Generate"
    const val NEW_SSH_KEY_SAVED = "New key saved. Add its public key to your servers."
    const val UNUSABLE_SSH_KEY_TAG = "item-detail-unusable-ssh-key"
    const val DETAIL_TAG = "item-detail"

    /** The Trash confirmation's text for [name]. */
    fun trashMessage(name: String) = "“$name” moves to Trash. You can restore it from there."

    /** The download confirmation's text for [filename]. */
    fun downloadMessage(filename: String) =
        "“$filename” will be decrypted and saved as a plain file where you choose. Anyone who can open " +
            "that place can read it. Pick a folder on this device: a cloud folder uploads it unencrypted."

    /** The attachment deletion's text for [filename]. */
    fun deleteAttachmentMessage(filename: String) = "“$filename” will be removed from this item on every device."

    /** "12 KB" and the like. */
    fun size(bytes: ULong): String {
        val value = bytes.toLong()
        return when {
            value < 1_024L -> "$value B"
            value < 1_024L * 1_024L -> "${value / 1_024L} KB"
            else -> "%.1f MB".format(value / (1_024.0 * 1_024.0))
        }
    }
}

/** What the item detail's controls do. [ItemDetailViewModel] does it. */
interface ItemDetailActions {
    fun copyField(field: DetailField)
    fun copySectionField(field: DetailSectionField)
    fun copyTotp(key: String)
    fun copyUrl(url: UrlBindingEntry)
    fun toggleFavorite()
    fun toggleArchived()
    fun requestTrash()
    fun dismissTrash()
    fun confirmTrash()
    fun setDefaultContactCard()
    fun syncFromSystemContact()
    fun openHistory()
    fun closeHistory()
    fun toggleVersion(version: HistoryVersion)
    fun requestRestore(version: HistoryVersion)
    fun dismissRestore()
    fun confirmRestore()
    fun openAddAttachment()
    fun closeAddAttachment()
    fun attachFile()
    fun attachText(filename: String, text: SecretInput)
    fun requestDownload(attachment: AttachmentSummary)
    fun dismissDownload()
    fun confirmDownload()
    fun requestDeleteAttachment(attachment: AttachmentSummary)
    fun dismissDeleteAttachment()
    fun confirmDeleteAttachment()
    fun requestNewSshKey()
    fun dismissNewSshKey()
    fun confirmNewSshKey()
}

/**
 * One item's detail, as a screen of the session graph. The TOTP codes tick
 * only while the screen is started; reveal state resets when it stops and
 * on every lock ([SecretValueText]).
 */
@Composable
fun ItemDetailRoute(
    vault: String,
    itemId: String,
    dependencies: ItemDetailDependencies,
    navigator: ItemDetailNavigator,
    modifier: Modifier = Modifier,
) {
    val viewModel: ItemDetailViewModel = viewModel(
        key = "item:$vault\u0000$itemId",
        factory = ItemDetailViewModel.factory(dependencies, vault, itemId),
    )
    val state by viewModel.state.collectAsState()
    LaunchedEffect(viewModel) { viewModel.reload() }
    LifecycleEventEffect(Lifecycle.Event.ON_START) { viewModel.onStart() }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { viewModel.onStop() }
    ItemDetailEffects(viewModel.effect, navigator)
    ItemDetailScreen(
        state = state,
        actions = viewModel,
        onEdit = { navigator.editItem(vault, itemId) },
        modifier = modifier,
    )
}

/** The item detail for [state]. Nothing in it is selectable: copies go through [actions]. */
@Composable
fun ItemDetailScreen(
    state: ItemDetailUiState,
    actions: ItemDetailActions,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val item = state.item
    Column(modifier.fillMaxSize().testTag(ItemDetailTexts.DETAIL_TAG)) {
        if (state.loading || state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (item == null) {
            if (!state.loading) {
                Text(ItemDetailTexts.NOT_FOUND, modifier = Modifier.padding(16.dp))
            }
            return@Column
        }
        ItemHeader(item, state.busy, actions, onEdit)
        Column(
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (item.needsRotation) RotationWarning()
            if (item.unusableSshKey) UnusableSshKeyWarning(state.busy, actions)
            Text(item.kind.removePrefix("#"), style = MaterialTheme.typography.labelLarge)
            ItemFields(item, state, actions)
            if (item.urls.isNotEmpty()) UrlList(item.urls, actions)
            item.sections.forEach { section -> SectionView(item, section, state, actions) }
            item.notes?.let { notes ->
                Heading(ItemDetailTexts.NOTES)
                SecretValueText(value = notes, revealKey = item.itemId to "notes")
            }
            if (item.tags.isNotEmpty()) {
                Heading(ItemDetailTexts.TAGS)
                Text(item.tags.joinToString(", "))
            }
            Attachments(item.attachments, state.busy, actions)
            if (item.isIdentity) ContactCardActions(item, state.busy, actions)
        }
    }
    item ?: return
    if (state.confirmTrash) {
        ConfirmDialog(
            title = ItemDetailTexts.TRASH_TITLE,
            message = ItemDetailTexts.trashMessage(item.name),
            confirmLabel = ItemDetailTexts.MOVE_TO_TRASH,
            onConfirm = actions::confirmTrash,
            onDismissRequest = actions::dismissTrash,
            destructive = true,
        )
    }
    state.pendingDownload?.let { attachment ->
        ConfirmDialog(
            title = ItemDetailTexts.DOWNLOAD_TITLE,
            message = ItemDetailTexts.downloadMessage(attachment.filename),
            confirmLabel = ItemDetailTexts.SAVE,
            onConfirm = actions::confirmDownload,
            onDismissRequest = actions::dismissDownload,
        )
    }
    state.pendingDelete?.let { attachment ->
        ConfirmDialog(
            title = ItemDetailTexts.DELETE_ATTACHMENT_TITLE,
            message = ItemDetailTexts.deleteAttachmentMessage(attachment.filename),
            confirmLabel = ItemDetailTexts.DELETE,
            onConfirm = actions::confirmDeleteAttachment,
            onDismissRequest = actions::dismissDeleteAttachment,
            destructive = true,
        )
    }
    if (state.confirmNewSshKey) {
        ConfirmDialog(
            title = ItemDetailTexts.NEW_SSH_KEY_TITLE,
            message = ItemDetailTexts.NEW_SSH_KEY_MESSAGE,
            confirmLabel = ItemDetailTexts.GENERATE,
            onConfirm = actions::confirmNewSshKey,
            onDismissRequest = actions::dismissNewSshKey,
        )
    }
    state.history?.let { history -> ItemHistorySheet(history, actions) }
    if (state.addingAttachment) AddAttachmentSheet(actions)
}

@Composable
private fun ItemHeader(item: ItemDetailView, busy: Boolean, actions: ItemDetailActions, onEdit: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            item.name,
            style = MaterialTheme.typography.titleLarge,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        IconButton(onClick = actions::toggleFavorite, enabled = !busy) {
            Icon(
                Icons.Filled.Star,
                contentDescription = if (item.favorite) ItemDetailTexts.REMOVE_FAVOURITE else ItemDetailTexts.ADD_FAVOURITE,
                tint = if (item.favorite) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f)
                },
            )
        }
        IconButton(onClick = onEdit, enabled = !busy) {
            Icon(Icons.Filled.Edit, contentDescription = ItemDetailTexts.EDIT)
        }
        Box {
            IconButton(onClick = { menu = true }, enabled = !busy) {
                Icon(Icons.Filled.MoreVert, contentDescription = ItemDetailTexts.MORE)
            }
            DernDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(
                    text = { Text(ItemDetailTexts.HISTORY) },
                    onClick = {
                        menu = false
                        actions.openHistory()
                    },
                )
                DropdownMenuItem(
                    text = { Text(if (item.archived) ItemDetailTexts.UNARCHIVE else ItemDetailTexts.ARCHIVE) },
                    onClick = {
                        menu = false
                        actions.toggleArchived()
                    },
                )
                DropdownMenuItem(
                    text = { Text(ItemDetailTexts.ADD_ATTACHMENT) },
                    onClick = {
                        menu = false
                        actions.openAddAttachment()
                    },
                )
                DropdownMenuItem(
                    text = { Text(ItemDetailTexts.MOVE_TO_TRASH, color = MaterialTheme.colorScheme.error) },
                    onClick = {
                        menu = false
                        actions.requestTrash()
                    },
                )
            }
        }
    }
}

@Composable
private fun RotationWarning() {
    Card(
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        ),
    ) {
        Row(
            modifier = Modifier.padding(12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Filled.Warning, contentDescription = null)
            Text(ItemDetailTexts.ROTATION_WARNING, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

/** An `#SshKey` whose key pair Rust found unusable, with the one-step replacement. */
@Composable
private fun UnusableSshKeyWarning(busy: Boolean, actions: ItemDetailActions) {
    Card(
        modifier = Modifier.testTag(ItemDetailTexts.UNUSABLE_SSH_KEY_TAG),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        ),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Warning, contentDescription = null)
                Text(ItemDetailTexts.UNUSABLE_SSH_KEY, style = MaterialTheme.typography.bodyMedium)
            }
            Button(onClick = actions::requestNewSshKey, enabled = !busy) { Text(ItemDetailTexts.NEW_SSH_KEY) }
        }
    }
}

@Composable
private fun ItemFields(item: ItemDetailView, state: ItemDetailUiState, actions: ItemDetailActions) {
    var showSecondary by remember(item.itemId) { mutableStateOf(false) }
    var showTertiary by remember(item.itemId) { mutableStateOf(false) }
    val byTier = item.fields.groupBy { it.tier }
    byTier[FieldTier.PRIMARY].orEmpty().forEach { FieldView(item, it, state, actions) }
    val secondary = byTier[FieldTier.SECONDARY].orEmpty()
    if (secondary.isNotEmpty()) {
        TextButton(onClick = { showSecondary = !showSecondary }) { Text(ItemDetailTexts.MORE_FIELDS) }
        if (showSecondary) secondary.forEach { FieldView(item, it, state, actions) }
    }
    val tertiary = byTier[FieldTier.TERTIARY].orEmpty()
    if (tertiary.isNotEmpty()) {
        TextButton(onClick = { showTertiary = !showTertiary }) { Text(ItemDetailTexts.LESS_COMMON_FIELDS) }
        if (showTertiary) tertiary.forEach { FieldView(item, it, state, actions) }
    }
}

@Composable
private fun FieldView(item: ItemDetailView, field: DetailField, state: ItemDetailUiState, actions: ItemDetailActions) {
    Column {
        Text(field.key, style = MaterialTheme.typography.labelMedium)
        when {
            field.totp -> TotpCodeView(state.totpCodes["field:${field.key}"], onCopy = { actions.copyTotp("field:${field.key}") })
            field.secret -> SecretValueText(
                value = field.value,
                revealKey = item.itemId to field.key,
                onCopy = { actions.copyField(field) },
            )
            else -> PlainValue(field.value, onCopy = { actions.copyField(field) })
        }
    }
}

@Composable
private fun PlainValue(value: String, onCopy: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(value, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        TextButton(onClick = onCopy) { Text(ItemDetailTexts.COPY) }
    }
}

@Composable
private fun TotpCodeView(code: TotpDisplay?, onCopy: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        when {
            code == null -> Text("••• •••", fontFamily = FontFamily.Monospace, modifier = Modifier.weight(1f))
            code.code == null -> Text(
                ItemDetailTexts.INVALID_TOTP,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.weight(1f),
            )
            else -> {
                Text(
                    code.code.chunked(3).joinToString(" "),
                    fontFamily = FontFamily.Monospace,
                    style = MaterialTheme.typography.titleLarge,
                    modifier = Modifier.weight(1f),
                )
                Text("${code.remaining}s", style = MaterialTheme.typography.labelMedium)
            }
        }
        TextButton(onClick = onCopy, enabled = code?.code != null) { Text(ItemDetailTexts.COPY_CODE) }
    }
}

@Composable
private fun UrlList(urls: List<UrlBindingEntry>, actions: ItemDetailActions) {
    Heading(ItemDetailTexts.URLS)
    urls.forEach { url ->
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(url.label?.let { "$it · ${url.url}" } ?: url.url, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text("Match: ${url.mode}", style = MaterialTheme.typography.labelSmall)
            }
            TextButton(onClick = { actions.copyUrl(url) }) { Text(ItemDetailTexts.COPY) }
        }
    }
}

@Composable
private fun SectionView(item: ItemDetailView, section: DetailSection, state: ItemDetailUiState, actions: ItemDetailActions) {
    Heading(section.title)
    section.fields.forEach { field ->
        Column {
            Text(field.label, style = MaterialTheme.typography.labelMedium)
            val totp = field.totpKey
            if (totp != null) {
                TotpCodeView(state.totpCodes[totp], onCopy = { actions.copyTotp(totp) })
            } else {
                // Every custom field is an open value: secret, whatever its kind.
                SecretValueText(
                    value = field.value,
                    revealKey = Triple(item.itemId, field.section, field.index),
                    onCopy = { actions.copySectionField(field) },
                )
            }
        }
    }
}

@Composable
private fun Attachments(attachments: List<AttachmentSummary>, busy: Boolean, actions: ItemDetailActions) {
    Heading(ItemDetailTexts.ATTACHMENTS)
    if (attachments.isEmpty()) {
        Text(ItemDetailTexts.NO_ATTACHMENTS, style = MaterialTheme.typography.bodyMedium)
    }
    attachments.forEach { attachment ->
        Column {
            Text(attachment.filename, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                "${attachment.mimeType} · ${ItemDetailTexts.size(attachment.sizeBytes)}",
                style = MaterialTheme.typography.labelSmall,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = { actions.requestDownload(attachment) }, enabled = !busy) {
                    Text(ItemDetailTexts.SAVE_TO_FILE)
                }
                TextButton(onClick = { actions.requestDeleteAttachment(attachment) }, enabled = !busy) {
                    Text(ItemDetailTexts.DELETE, color = MaterialTheme.colorScheme.error)
                }
            }
        }
    }
}

@Composable
private fun ContactCardActions(item: ItemDetailView, busy: Boolean, actions: ItemDetailActions) {
    HorizontalDivider()
    if (item.defaultContactCard) {
        Text(ItemDetailTexts.DEFAULT_CONTACT_CARD, style = MaterialTheme.typography.labelLarge)
    } else {
        TextButton(onClick = actions::setDefaultContactCard, enabled = !busy) {
            Text(ItemDetailTexts.SET_DEFAULT_CONTACT_CARD)
        }
    }
    TextButton(onClick = actions::syncFromSystemContact, enabled = !busy) { Text(ItemDetailTexts.SYNC_FROM_CONTACT) }
}

@Composable
internal fun Heading(text: String) {
    Text(text, style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 8.dp))
}

/**
 * Shows [effect]'s messages and failures in the shell's snackbar host and
 * leaves the item after it went to Trash. A [DernFailure.Locked] shows
 * nothing: the root is already leaving for the lock screen.
 */
@Composable
internal fun ItemDetailEffects(effect: Flow<ItemDetailEffect>, navigator: ItemDetailNavigator) {
    val snackbars = LocalSnackbarHostState.current
    val currentNavigator by rememberUpdatedState(navigator)
    LaunchedEffect(effect, snackbars) {
        fun show(text: String) {
            if (snackbars != null) launch { snackbars.showSnackbar(text) }
        }
        effect.collect { event ->
            when (event) {
                is ItemDetailEffect.Message -> show(event.text)
                ItemDetailEffect.Closed -> currentNavigator.close()
                is ItemDetailEffect.Failure -> when (val failure = event.failure) {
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

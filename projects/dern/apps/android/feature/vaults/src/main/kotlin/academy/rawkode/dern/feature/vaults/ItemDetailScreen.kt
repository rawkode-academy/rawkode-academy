package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.components.LabelledValue
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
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
    const val FEWER_FIELDS = "Show fewer fields"
    const val URLS = "Websites and apps"
    const val NOTES = "Notes"
    const val CONTACT_CARD = "Contact card"
    const val ATTACHMENTS = "Attachments"
    const val SAVE_TO_FILE = "Save to file"
    const val DELETE = "Delete"
    const val COPY_CODE = "Copy code"
    const val INVALID_TOTP = "This one-time password secret is not valid."
    const val SET_DEFAULT_CONTACT_CARD = "Use as my contact card"
    const val DEFAULT_CONTACT_CARD = "This is your contact card"
    const val SYNC_FROM_CONTACT = "Update from contacts"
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
        websiteIcon = dependencies.websiteIcon,
    )
}

/** The item detail for [state]. Nothing in it is selectable: copies go through [actions]. */
@Composable
fun ItemDetailScreen(
    state: ItemDetailUiState,
    actions: ItemDetailActions,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
    websiteIcon: WebsiteIconLoader? = null,
) {
    val item = state.item
    Column(modifier.fillMaxSize().testTag(ItemDetailTexts.DETAIL_TAG)) {
        if (item != null) {
            // The name is the heading below, large and in full.
            val currentItem by rememberUpdatedState(item)
            val busy by rememberUpdatedState(state.busy)
            val currentEdit by rememberUpdatedState(onEdit)
            ScreenBar("") { ItemBarActions(currentItem, busy, actions) { currentEdit() } }
        }
        Box(Modifier.fillMaxWidth().height(4.dp)) {
            if (state.loading || state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (item == null) {
            if (!state.loading) {
                EmptyState(icon = DernIcons.Error, title = ItemDetailTexts.NOT_FOUND)
            }
            return@Column
        }
        Column(
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            ItemHeading(item, websiteIcon)
            if (item.needsRotation) Callout(ItemDetailTexts.ROTATION_WARNING, tone = CalloutTone.Danger)
            if (item.unusableSshKey) UnusableSshKeyWarning(state.busy, actions)
            ItemFields(item, state, actions)
            if (item.urls.isNotEmpty()) UrlList(item.urls, actions)
            item.sections.filterNot { isInternalSection(it.title) }
                .forEach { section -> SectionView(item, section, state, actions) }
            item.notes?.let { notes ->
                DernGroup(title = ItemDetailTexts.NOTES) {
                    ValuePanel { SecretValueText(value = notes, revealKey = item.itemId to "notes") }
                }
            }
            if (item.attachments.isNotEmpty()) Attachments(item.attachments, state.busy, actions)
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

/** What the item is: its icon, its name, its kind and its tags. */
@Composable
private fun ItemHeading(
    item: ItemDetailView,
    websiteIcon: WebsiteIconLoader?,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ItemIcon(
            title = item.name,
            kind = item.kind,
            size = 64.dp,
            iconKey = item.vault to item.itemId,
            loadIcon = websiteIcon?.let { load -> { load(item.vault, item.itemId) } },
        )
        Column(Modifier.weight(1f)) {
            Text(
                item.name,
                style = MaterialTheme.typography.headlineSmall,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            Text(
                listOfNotNull(itemKindLabel(item.kind), "Archived".takeIf { item.archived }).joinToString(" · "),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    if (item.tags.isNotEmpty()) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item.tags.forEach { tag -> Tag(tag) }
        }
    }
}

@Composable
private fun Tag(text: String) {
    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
        Row(
            modifier = Modifier.padding(start = 10.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                DernIcons.Label,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(16.dp),
            )
            Text(text, style = MaterialTheme.typography.labelLarge)
        }
    }
}

@Composable
private fun ItemBarActions(item: ItemDetailView, busy: Boolean, actions: ItemDetailActions, onEdit: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    IconButton(onClick = actions::toggleFavorite, enabled = !busy) {
        Icon(
            if (item.favorite) DernIcons.Star else DernIcons.StarBorder,
            contentDescription = if (item.favorite) ItemDetailTexts.REMOVE_FAVOURITE else ItemDetailTexts.ADD_FAVOURITE,
            tint = if (item.favorite) MaterialTheme.colorScheme.primary else LocalContentColor.current,
        )
    }
    IconButton(onClick = onEdit, enabled = !busy) {
        Icon(DernIcons.Edit, contentDescription = ItemDetailTexts.EDIT)
    }
    Box {
        IconButton(onClick = { menu = true }, enabled = !busy) {
            Icon(DernIcons.MoreVert, contentDescription = ItemDetailTexts.MORE)
        }
        DernDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            @Composable
            fun Choice(label: String, icon: ImageVector, destructive: Boolean = false, action: () -> Unit) {
                val tint = if (destructive) MaterialTheme.colorScheme.error else LocalContentColor.current
                DropdownMenuItem(
                    text = { Text(label, color = tint) },
                    leadingIcon = {
                        Icon(
                            icon,
                            contentDescription = null,
                            tint = if (destructive) tint else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                    onClick = {
                        menu = false
                        action()
                    },
                )
            }
            Choice(ItemDetailTexts.HISTORY, DernIcons.History) { actions.openHistory() }
            Choice(ItemDetailTexts.ADD_ATTACHMENT, DernIcons.Attachment) { actions.openAddAttachment() }
            if (item.archived) {
                Choice(ItemDetailTexts.UNARCHIVE, DernIcons.Unarchive) { actions.toggleArchived() }
            } else {
                Choice(ItemDetailTexts.ARCHIVE, DernIcons.Archive) { actions.toggleArchived() }
            }
            Choice(ItemDetailTexts.MOVE_TO_TRASH, DernIcons.Delete, destructive = true) { actions.requestTrash() }
        }
    }
}

/** An `#SshKey` whose key pair Rust found unusable, with the one-step replacement. */
@Composable
private fun UnusableSshKeyWarning(busy: Boolean, actions: ItemDetailActions) {
    Callout(
        ItemDetailTexts.UNUSABLE_SSH_KEY,
        modifier = Modifier.testTag(ItemDetailTexts.UNUSABLE_SSH_KEY_TAG),
        tone = CalloutTone.Danger,
    ) {
        Button(onClick = actions::requestNewSshKey, enabled = !busy) { Text(ItemDetailTexts.NEW_SSH_KEY) }
    }
}

/**
 * The item's own fields. The ones people rarely need stay behind "Show more
 * fields": every less common one, and the secondary ones that are secret. A
 * secondary field in clear, such as the city of an address, just shows.
 */
@Composable
private fun ItemFields(item: ItemDetailView, state: ItemDetailUiState, actions: ItemDetailActions) {
    var expanded by remember(item.itemId) { mutableStateOf(false) }
    // The websites below say it too, with how they match.
    val bound = item.urls.mapTo(HashSet()) { it.url }
    val fields = item.fields.filter { it.value.isNotEmpty() && (it.secret || it.value !in bound) }
    val (extra, shown) = fields.partition {
        it.tier == FieldTier.TERTIARY || it.tier == FieldTier.SECONDARY && it.secret
    }
    if (fields.isEmpty()) return
    DernGroup {
        shown.forEach { FieldView(item, it, state, actions) }
        if (expanded) extra.forEach { FieldView(item, it, state, actions) }
        if (extra.isNotEmpty()) {
            DernRow(
                title = if (expanded) ItemDetailTexts.FEWER_FIELDS else ItemDetailTexts.MORE_FIELDS,
                onClick = { expanded = !expanded },
                trailing = {
                    Icon(
                        if (expanded) DernIcons.ExpandLess else DernIcons.ExpandMore,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
    }
}

/** The block one value sits in. */
@Composable
private fun ValuePanel(value: @Composable () -> Unit) {
    GroupPanel(contentPadding = PaddingValues(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp)) { value() }
}

@Composable
private fun FieldView(item: ItemDetailView, field: DetailField, state: ItemDetailUiState, actions: ItemDetailActions) {
    val label = fieldLabel(field.key)
    val code = "field:${field.key}"
    ValuePanel {
        when {
            field.totp -> TotpCodeView(label, state.totpCodes[code], onCopy = { actions.copyTotp(code) })
            field.secret -> SecretValueText(
                value = field.value,
                revealKey = item.itemId to field.key,
                onCopy = { actions.copyField(field) },
                label = label,
            )
            else -> LabelledValue(label, buttons = { CopyButton(onCopy = { actions.copyField(field) }) }) {
                Text(field.value, style = MaterialTheme.typography.bodyLarge)
            }
        }
    }
}

@Composable
private fun TotpCodeView(label: String, code: TotpDisplay?, onCopy: () -> Unit) {
    LabelledValue(
        label = label,
        buttons = {
            if (code?.code != null) TimeLeft(code)
            CopyButton(onCopy, enabled = code?.code != null, label = ItemDetailTexts.COPY_CODE)
        },
    ) {
        when {
            code == null -> Text("••• •••", style = MaterialTheme.typography.titleLarge)
            code.code == null -> Text(ItemDetailTexts.INVALID_TOTP, color = MaterialTheme.colorScheme.error)
            else -> Text(
                code.code.chunked(3).joinToString(" "),
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
    }
}

/** How long the code still works, as a ring that empties around the seconds. */
@Composable
private fun TimeLeft(code: TotpDisplay) {
    val ending = code.remaining <= TOTP_ENDING_SECONDS
    val color = if (ending) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary
    Box(contentAlignment = Alignment.Center) {
        CircularProgressIndicator(
            progress = { code.remaining.toFloat() / code.period.coerceAtLeast(1) },
            color = color,
            trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
            strokeWidth = 3.dp,
            gapSize = 0.dp,
            modifier = Modifier.size(32.dp),
        )
        Text(
            code.remaining.toString(),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

private const val TOTP_ENDING_SECONDS = 5

@Composable
private fun UrlList(urls: List<UrlBindingEntry>, actions: ItemDetailActions) {
    DernGroup(title = ItemDetailTexts.URLS) {
        urls.forEach { url ->
            val app = url.url.startsWith(ANDROID_APP_SCHEME)
            DernRow(
                title = url.label?.takeIf { it.isNotBlank() } ?: url.url.shownAddress(),
                subtitle = listOfNotNull(
                    url.url.shownAddress().takeIf { !url.label.isNullOrBlank() },
                    matchModeNote(url.mode),
                ).joinToString(" · ").ifEmpty { null },
                leading = {
                    Icon(
                        if (app) DernIcons.PhoneLock else DernIcons.Web,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
                action = { CopyButton(onCopy = { actions.copyUrl(url) }) },
            )
        }
    }
}

private const val ANDROID_APP_SCHEME = "androidapp://"

/** The address without what every address has. An `http` one keeps its scheme: it is worth noticing. */
private fun String.shownAddress(): String = removePrefix("https://").removePrefix(ANDROID_APP_SCHEME).removeSuffix("/")

@Composable
private fun SectionView(item: ItemDetailView, section: DetailSection, state: ItemDetailUiState, actions: ItemDetailActions) {
    DernGroup(title = section.title) {
        section.fields.forEach { field ->
            ValuePanel {
                val totp = field.totpKey
                when {
                    totp != null ->
                        TotpCodeView(field.label, state.totpCodes[totp], onCopy = { actions.copyTotp(totp) })
                    field.secret -> SecretValueText(
                        value = field.value,
                        revealKey = Triple(item.itemId, field.section, field.index),
                        onCopy = { actions.copySectionField(field) },
                        label = field.label,
                    )
                    else -> LabelledValue(
                        field.label,
                        buttons = { CopyButton(onCopy = { actions.copySectionField(field) }) },
                    ) {
                        Text(field.value, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        }
    }
}

@Composable
private fun Attachments(attachments: List<AttachmentSummary>, busy: Boolean, actions: ItemDetailActions) {
    DernGroup(title = ItemDetailTexts.ATTACHMENTS) {
        attachments.forEach { attachment ->
            DernRow(
                title = attachment.filename,
                subtitle = ItemDetailTexts.size(attachment.sizeBytes),
                leading = { RowIcon(DernIcons.Document) },
                action = {
                    Row {
                        IconButton(onClick = { actions.requestDownload(attachment) }, enabled = !busy) {
                            Icon(DernIcons.Download, contentDescription = ItemDetailTexts.SAVE_TO_FILE)
                        }
                        IconButton(onClick = { actions.requestDeleteAttachment(attachment) }, enabled = !busy) {
                            Icon(DernIcons.Delete, contentDescription = ItemDetailTexts.DELETE)
                        }
                    }
                },
            )
        }
    }
}

@Composable
private fun ContactCardActions(item: ItemDetailView, busy: Boolean, actions: ItemDetailActions) {
    DernGroup(title = ItemDetailTexts.CONTACT_CARD) {
        if (item.defaultContactCard) {
            DernRow(title = ItemDetailTexts.DEFAULT_CONTACT_CARD, leading = { RowIcon(DernIcons.Check) })
        } else {
            DernRow(
                title = ItemDetailTexts.SET_DEFAULT_CONTACT_CARD,
                enabled = !busy,
                onClick = actions::setDefaultContactCard,
                leading = { RowIcon(DernIcons.Contacts) },
            )
        }
        DernRow(
            title = ItemDetailTexts.SYNC_FROM_CONTACT,
            enabled = !busy,
            onClick = actions::syncFromSystemContact,
            leading = { RowIcon(DernIcons.Sync) },
        )
    }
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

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
import academy.rawkode.dern.ui.components.GroupDivider
import academy.rawkode.dern.ui.components.LabelledValue
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import academy.rawkode.dern.ui.text.COPY_LABEL
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.text.MaskedText
import academy.rawkode.dern.ui.text.RevealButton
import academy.rawkode.dern.ui.text.SecretReveal
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.text.rememberSecretReveal
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import academy.rawkode.dern.ui.theme.mono
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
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
    const val MORE_FIELDS = "More"
    const val COPY_ADDRESS = "Copy address"
    const val NO_BROWSER = "No app here opens this address."
    const val URLS = "Websites and apps"
    const val NOTES = "Notes"
    const val CONTACT_CARD = "Contact card"
    const val ATTACHMENTS = "Attachments"
    const val SAVE_TO_FILE = "Save to file"
    const val DELETE = "Delete"
    const val COPY_CODE = "Copy code"
    const val INVALID_TOTP = "The secret this code is made from is not valid."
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

    /** The button that opens [site]. */
    fun open(site: String) = "Open $site"

    /** The row that leads to the version history. */
    fun changed(seconds: Long) =
        if (seconds <= 0L) HISTORY else "Changed ${ItemSheetTexts.day(seconds)}"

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
                .padding(start = 12.dp, end = 12.dp, bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            val face = CardFields.of(item)
            // A card carries its own name.
            if (face != null) CardFace(item, face, actions) else ItemHeading(item, websiteIcon)
            if (item.tags.isNotEmpty()) Tags(item.tags)
            if (item.needsRotation) Callout(ItemDetailTexts.ROTATION_WARNING, tone = CalloutTone.Danger)
            if (item.unusableSshKey) UnusableSshKeyWarning(state.busy, actions)
            ItemFields(item, face, state, actions)
            item.sections.filterNot { isInternalSection(it.title) }
                .forEach { section -> SectionView(item, section, state, actions) }
            if (item.attachments.isNotEmpty()) Attachments(item.attachments, state.busy, actions)
            if (item.isIdentity) ContactCardActions(item, state.busy, actions)
            DernRow(
                title = ItemDetailTexts.changed(item.updatedAt),
                shape = RoundedCornerShape(DernRadius.Panel),
                onClick = actions::openHistory,
                leading = { RowIcon(DernIcons.History) },
                trailing = { RowChevron() },
            )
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

/** What the item is: its icon, its name and its kind. */
@Composable
private fun ItemHeading(
    item: ItemDetailView,
    websiteIcon: WebsiteIconLoader?,
) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ItemIcon(
            title = item.name,
            kind = item.kind,
            size = LocalDernMetrics.current.largeTile,
            iconKey = item.vault to item.itemId,
            loadIcon = websiteIcon?.let { load -> { load(item.vault, item.itemId) } },
        )
        Column(Modifier.weight(1f)) {
            Text(
                item.name,
                style = MaterialTheme.typography.headlineSmall.copy(fontSize = LocalDernMetrics.current.itemTitle),
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            Text(
                item.kindAndVault,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** "Login in Personal", and whether it is archived. */
private val ItemDetailView.kindAndVault: String
    get() = listOfNotNull(
        vaultName?.let { "${itemKindLabel(kind)} in $it" } ?: itemKindLabel(kind),
        "Archived".takeIf { archived },
    ).joinToString(" · ")

@Composable
private fun Tags(tags: List<String>) {
    FlowRow(
        modifier = Modifier.padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        tags.forEach { tag -> Tag(tag) }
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
 * The item's own fields: the ones it is opened for, its websites, then
 * [ItemDetailTexts.MORE_FIELDS] with the less common ones and the notes. A
 * secondary field in clear, such as the city of an address, is not worth
 * looking for further down, nor is a card's PIN: at a till it is what is needed.
 */
@Composable
private fun ItemFields(
    item: ItemDetailView,
    face: CardFields?,
    state: ItemDetailUiState,
    actions: ItemDetailActions,
) {
    // The websites below say it too, with how they match.
    val bound = item.urls.mapTo(HashSet()) { it.url }
    val fields = item.fields.filter {
        it.value.isNotEmpty() && (it.secret || it.value !in bound) && face?.holds(it) != true
    }
    val (extra, shown) = fields.partition {
        it.tier == FieldTier.TERTIARY || it.tier == FieldTier.SECONDARY && it.secret && face == null
    }
    if (shown.isNotEmpty()) {
        DernGroup { Divided(shown) { FieldView(item, it, state, actions) } }
    }
    Websites(item.urls, actions)
    val notes = item.notes
    if (extra.isEmpty() && notes == null) return
    DernGroup(title = ItemDetailTexts.MORE_FIELDS) {
        Divided(extra) { FieldView(item, it, state, actions) }
        if (notes != null) {
            if (extra.isNotEmpty()) GroupDivider()
            ValuePanel {
                SecretValueText(value = notes, revealKey = item.itemId to "notes", label = ItemDetailTexts.NOTES)
            }
        }
    }
}

/** [each] of [fields], with a line between two of them. */
@Composable
private fun <T> Divided(fields: List<T>, each: @Composable (T) -> Unit) {
    fields.forEachIndexed { index, field ->
        if (index > 0) GroupDivider()
        each(field)
    }
}

/** What a payment card has printed on it. */
private class CardFields(
    val number: DetailField,
    val expiry: DetailField?,
    val cvc: DetailField?,
    val holder: DetailField?,
) {
    /** Whether the face is where [field] is read and copied. The holder is on it too, but copied below. */
    fun holds(field: DetailField) = field === number || field === expiry || field === cvc

    companion object {
        /** The card in [item], or `null` when it is not one. */
        fun of(item: ItemDetailView): CardFields? {
            if (item.kind != CARD_KIND) return null
            fun field(key: String) = item.fields.firstOrNull { it.key == key && it.value.isNotEmpty() }
            return CardFields(field("number") ?: return null, field("expiry"), field("cvc"), field("holder"))
        }
    }
}

private const val CARD_KIND = "#CreditCard"

private const val CARD_DOTS = "••••"

/** A number shorter than this would give away too much with its last four digits. */
private const val SHORTEST_CARD_NUMBER = 12

/**
 * The end of a card [number], as a receipt prints it: enough to tell two
 * cards apart, and not enough to pay with. `null` for anything that is not
 * a whole card number.
 */
internal fun cardEnding(number: String): String? =
    number.filter { it.isDigit() }.takeIf { it.length >= SHORTEST_CARD_NUMBER }?.takeLast(CARD_DOTS.length)

/** A payment card as it looks, with what a shop asks for one tap away under it. */
@Composable
private fun CardFace(item: ItemDetailView, card: CardFields, actions: ItemDetailActions) {
    val scheme = MaterialTheme.colorScheme
    val reveal = rememberSecretReveal(item.itemId to card.number.key)
    val ending = cardEnding(card.number.value)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(
            modifier = Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(DernRadius.Panel))
                .background(scheme.primaryContainer)
                .padding(start = 20.dp, end = 8.dp, top = 14.dp, bottom = 18.dp),
            verticalArrangement = Arrangement.spacedBy(30.dp),
        ) {
            CompositionLocalProvider(LocalContentColor provides scheme.onPrimaryContainer) {
                Row(verticalAlignment = Alignment.Top) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            item.name,
                            style = MaterialTheme.typography.titleLarge,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.semantics { heading() },
                        )
                        Text(item.kindAndVault, style = MaterialTheme.typography.bodyMedium)
                    }
                    RevealButton(reveal, tint = scheme.onPrimaryContainer)
                }
                MaskedText(
                    value = card.number.value.filter { it.isDigit() }.chunked(CARD_DOTS.length).joinToString(" ")
                        .ifEmpty { card.number.value },
                    reveal = reveal,
                    style = MaterialTheme.typography.titleLarge,
                    mask = "$CARD_DOTS $CARD_DOTS $CARD_DOTS ${ending ?: CARD_DOTS}",
                )
                CardFoot(card)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            CardPart("Number", card.number, reveal, ending ?: CARD_DOTS, actions, shown = ending)
            card.expiry?.let { CardPart("Expiry", it, reveal, CARD_DOTS, actions) }
            card.cvc?.let { CardPart("CVC", it, reveal, "•••", actions) }
        }
    }
}

/** Who the card belongs to and until when, printed along its bottom; a secret one is left to the rows below. */
@Composable
private fun CardFoot(card: CardFields) {
    val holder = card.holder?.takeUnless { it.secret }?.value
    val expiry = card.expiry?.takeUnless { it.secret }?.value
    if (holder == null && expiry == null) return
    // Both are said again below, where they can be copied.
    Row(Modifier.padding(end = 12.dp).clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            holder.orEmpty(),
            style = MaterialTheme.typography.bodyMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (expiry != null) Text(expiry, style = MaterialTheme.typography.bodyMedium)
    }
}

/** One part of a card: tapping it copies it. [shown] stands in for a value that is too long here. */
@Composable
private fun RowScope.CardPart(
    label: String,
    field: DetailField,
    reveal: SecretReveal,
    mask: String,
    actions: ItemDetailActions,
    shown: String? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val style = MaterialTheme.typography.titleMedium
    Row(
        modifier = Modifier
            .weight(1f)
            .heightIn(min = 64.dp)
            .clip(RoundedCornerShape(18.dp))
            .background(scheme.secondaryContainer)
            .clickable(role = Role.Button, onClickLabel = COPY_LABEL) { actions.copyField(field) }
            .padding(start = 14.dp, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CompositionLocalProvider(LocalContentColor provides scheme.onSecondaryContainer) {
            Column(Modifier.weight(1f)) {
                Text(label, style = MaterialTheme.typography.labelMedium, maxLines = 1)
                if (field.secret && shown == null) {
                    MaskedText(field.value, reveal, style, mask = mask, maxLines = 1)
                } else {
                    Text(shown ?: field.value, style = style, maxLines = 1)
                }
            }
            Icon(DernIcons.Copy, contentDescription = null, modifier = Modifier.size(18.dp))
        }
    }
}

/** The block one value sits in. */
@Composable
private fun ValuePanel(value: @Composable () -> Unit) {
    Box(
        modifier = Modifier.fillMaxWidth().heightIn(min = LocalDernMetrics.current.field)
            .padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
        contentAlignment = Alignment.CenterStart,
    ) { value() }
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
                Text(field.value, style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium))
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
                style = MaterialTheme.typography.titleLarge.mono(),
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

/** The first website as a button that opens it; the others, and any that match in an unusual way, as a list. */
@Composable
private fun Websites(urls: List<UrlBindingEntry>, actions: ItemDetailActions) {
    val site = urls.firstOrNull { siteName(listOf(it.url)) != null }
    if (site != null) {
        Row(
            modifier = Modifier.padding(end = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val open = rememberOpenAddress()
            FilledTonalButton(onClick = { open(site.url) }, modifier = Modifier.weight(1f).heightIn(min = 48.dp)) {
                Icon(DernIcons.OpenInNew, contentDescription = null, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(8.dp))
                Text(
                    ItemDetailTexts.open(siteName(listOf(site.url)).orEmpty()),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            CopyButton(onCopy = { actions.copyUrl(site) }, label = ItemDetailTexts.COPY_ADDRESS)
        }
    }
    val plain = site != null && site.label.isNullOrBlank() && matchModeNote(site.mode) == null
    val listed = if (plain) urls - site else urls
    if (listed.isEmpty()) return
    DernGroup(title = ItemDetailTexts.URLS) {
        listed.forEach { url ->
            val app = url.url.startsWith(ANDROID_APP_SCHEME)
            DernRow(
                title = url.label?.takeIf { it.isNotBlank() } ?: url.url.shownAddress(),
                subtitle = listOfNotNull(
                    url.url.shownAddress().takeIf { !url.label.isNullOrBlank() },
                    matchModeNote(url.mode),
                ).joinToString(" · ").ifEmpty { null },
                leading = { RowIcon(if (app) DernIcons.PhoneLock else DernIcons.Web) },
                action = { CopyButton(onCopy = { actions.copyUrl(url) }, label = ItemDetailTexts.COPY_ADDRESS) },
            )
        }
    }
}

/** Opens a web address in the browser. Only ever called with one [siteName] accepts: `http` or `https`. */
@Composable
private fun rememberOpenAddress(): (String) -> Unit {
    val browser = LocalUriHandler.current
    val snackbars = LocalSnackbarHostState.current
    val scope = rememberCoroutineScope()
    return { url ->
        try {
            browser.openUri(url)
        } catch (_: IllegalArgumentException) {
            if (snackbars != null) scope.launch { snackbars.showSnackbar(ItemDetailTexts.NO_BROWSER) }
        }
    }
}

private const val ANDROID_APP_SCHEME = "androidapp://"

/** The address without what every address has. An `http` one keeps its scheme: it is worth noticing. */
private fun String.shownAddress(): String = removePrefix("https://").removePrefix(ANDROID_APP_SCHEME).removeSuffix("/")

@Composable
private fun SectionView(item: ItemDetailView, section: DetailSection, state: ItemDetailUiState, actions: ItemDetailActions) {
    DernGroup(title = section.title) {
        Divided(section.fields) { field ->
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
                        Text(field.value, style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium))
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

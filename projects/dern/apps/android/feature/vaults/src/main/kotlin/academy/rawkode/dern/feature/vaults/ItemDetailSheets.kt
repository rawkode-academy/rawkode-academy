package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.ui.text.DernTextField
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** Texts and tags of the history and attachment sheets, shared with the tests. */
object ItemSheetTexts {
    const val HISTORY_TITLE = "Version history"
    const val NO_HISTORY = "No earlier versions."
    const val FIRST_VERSION = "The first version."
    const val RESTORE = "Restore"
    const val RESTORE_TITLE = "Restore this version?"
    const val CURRENT = "Current version"
    const val HISTORY_TAG = "item-history"
    const val ADD_TITLE = "Add an encrypted attachment"
    const val CHOOSE_FILE = "Choose a file (up to 32 MB)"
    const val OR_TEXT = "Or attach text"
    const val FILENAME = "File name"
    const val CONTENTS = "Contents"
    const val ATTACH_TEXT = "Attach text"

    /** The restore confirmation's text for [version]. */
    fun restoreMessage(version: ULong) =
        "Version $version becomes the newest version. The current one stays in the history."

    /** A version's title. */
    fun versionTitle(version: HistoryVersion) = "Version ${version.version} · ${version.name}"

    /** What a change shows: the values, or only that a secret changed. */
    fun change(row: DiffRow): String = when {
        row.concealed -> CONCEALED_CHANGE
        row.change == "added" -> "added: ${row.newValue.orEmpty()}"
        row.change == "removed" -> "removed: ${row.oldValue.orEmpty()}"
        else -> "${row.oldValue.orEmpty()} → ${row.newValue.orEmpty()}"
    }

    /** When [seconds] (Unix time) was, in the device's zone. */
    fun date(seconds: Long): String = if (seconds <= 0L) {
        "Unknown date"
    } else {
        DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM)
            .withZone(ZoneId.systemDefault())
            .format(Instant.ofEpochSecond(seconds))
    }
}

/**
 * The version history: each version's date and device, and on tap what it
 * changed from the one before it. A secret's change shows only
 * [CONCEALED_CHANGE]; restoring asks first.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ItemHistorySheet(history: HistoryState, actions: ItemDetailActions) {
    DernBottomSheet(onDismissRequest = actions::closeHistory) {
        Column(Modifier.padding(horizontal = 16.dp).testTag(ItemSheetTexts.HISTORY_TAG)) {
            Text(ItemSheetTexts.HISTORY_TITLE, style = MaterialTheme.typography.titleLarge)
            if (history.loading) LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 8.dp))
            if (!history.loading && history.versions.isEmpty()) {
                Text(ItemSheetTexts.NO_HISTORY, modifier = Modifier.padding(vertical = 8.dp))
            }
            LazyColumn {
                items(history.versions, key = { it.version.toString() }) { version ->
                    VersionRow(
                        version = version,
                        current = version == history.versions.firstOrNull(),
                        expanded = history.expanded == version.version,
                        diff = history.diffs[version.version],
                        actions = actions,
                    )
                    HorizontalDivider()
                }
            }
        }
    }
    history.restoreCandidate?.let { version ->
        ConfirmDialog(
            title = ItemSheetTexts.RESTORE_TITLE,
            message = ItemSheetTexts.restoreMessage(version.version),
            confirmLabel = ItemSheetTexts.RESTORE,
            onConfirm = actions::confirmRestore,
            onDismissRequest = actions::dismissRestore,
        )
    }
}

@Composable
private fun VersionRow(
    version: HistoryVersion,
    current: Boolean,
    expanded: Boolean,
    diff: List<DiffRow>?,
    actions: ItemDetailActions,
) {
    Column(Modifier.fillMaxWidth().clickable { actions.toggleVersion(version) }.padding(vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(ItemSheetTexts.versionTitle(version), style = MaterialTheme.typography.bodyLarge)
                Text(
                    listOfNotNull(
                        ItemSheetTexts.date(version.updatedAt),
                        ItemSheetTexts.CURRENT.takeIf { current },
                    ).joinToString(" · "),
                    style = MaterialTheme.typography.labelSmall,
                )
            }
            if (!current) TextButton(onClick = { actions.requestRestore(version) }) { Text(ItemSheetTexts.RESTORE) }
        }
        if (expanded) {
            when {
                version.previous == null -> Text(ItemSheetTexts.FIRST_VERSION, style = MaterialTheme.typography.bodySmall)
                diff == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
                else -> diff.forEach { row ->
                    Text("${row.key}: ${ItemSheetTexts.change(row)}", style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

/**
 * Adds an encrypted attachment: a file picked through the Storage Access
 * Framework (at most 32 MB, read through a bounded stream), or typed text.
 * The text goes in a secret field whose keyboard does not learn it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AddAttachmentSheet(actions: ItemDetailActions) {
    var filename by remember { mutableStateOf("") }
    val contents = rememberSecretFieldState()
    DernBottomSheet(onDismissRequest = actions::closeAddAttachment) {
        Column(
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(ItemSheetTexts.ADD_TITLE, style = MaterialTheme.typography.titleLarge)
            Button(onClick = actions::attachFile, modifier = Modifier.fillMaxWidth()) {
                Text(ItemSheetTexts.CHOOSE_FILE)
            }
            Heading(ItemSheetTexts.OR_TEXT)
            DernTextField(
                value = filename,
                onValueChange = { filename = it },
                label = ItemSheetTexts.FILENAME,
                modifier = Modifier.fillMaxWidth(),
            )
            SecretTextField(
                state = contents,
                label = ItemSheetTexts.CONTENTS,
                multiline = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedButton(
                onClick = {
                    actions.attachText(filename, contents.read())
                    contents.clear()
                },
                enabled = filename.isNotBlank() && !contents.isEmpty,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(ItemSheetTexts.ATTACH_TEXT)
            }
        }
    }
}

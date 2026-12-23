package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.reauthentication.RiskAcknowledgementDialog
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel

/** Test tags of the transfer screens. */
object TransferTags {
    const val IMPORT_PASTE_FIELD = "transfer-import-paste"
    const val IMPORT_PASSWORD_FIELD = "transfer-import-password"
    const val IMPORT_PREVIEW = "transfer-import-preview"
    const val IMPORT_APPLY = "transfer-import-apply"
    const val BACKUP_CREATE = "transfer-backup-create"
    const val BACKUP_RESTORE = "transfer-backup-restore"
    const val PLAINTEXT_EXPORT = "transfer-plaintext-export"
    const val EXACT_CSV = "transfer-exact-csv"
}

/** Whether [route] is one of the transfer screens [TransferRoute] shows. */
val DernRoute.isTransferRoute: Boolean
    get() = this == DernRoute.ImportBackup || this == DernRoute.Import ||
        this == DernRoute.Backup || this == DernRoute.PlaintextExport

/**
 * The transfer screen for [route] (see [isTransferRoute]); nothing for any
 * other route. Its view models live in the session's store for the route,
 * so a lock clears them.
 */
@Composable
fun TransferRoute(route: DernRoute, dependencies: TransferDependencies, onOpen: (DernRoute) -> Unit) {
    when (route) {
        DernRoute.ImportBackup -> TransferHubScreen(onOpen)
        DernRoute.Import -> ImportScreen(viewModel { ImportViewModel(dependencies) })
        DernRoute.Backup -> BackupScreen(viewModel { BackupViewModel(dependencies) })
        DernRoute.PlaintextExport -> PlaintextExportScreen(viewModel { PlaintextExportViewModel(dependencies) })
        else -> Unit
    }
}

/** Import & Backup: the three screens, each with what it does. */
@Composable
fun TransferHubScreen(onOpen: (DernRoute) -> Unit) {
    Column(Modifier.fillMaxSize()) {
        TransferHubEntry(
            title = "Import",
            description = "From 1Password, Bitwarden, KeePass, a browser, a .env or JSON file, passkeys or a backup.",
        ) { onOpen(DernRoute.Import) }
        HorizontalDivider()
        TransferHubEntry(
            title = "Encrypted backup",
            description = "Save a password-protected .dern-backup to a file, or restore one.",
        ) { onOpen(DernRoute.Backup) }
        HorizontalDivider()
        TransferHubEntry(
            title = "Export passwords",
            description = "Save every item, unencrypted, as CSV or JSON. Needs re-authentication.",
        ) { onOpen(DernRoute.PlaintextExport) }
    }
}

@Composable
private fun TransferHubEntry(title: String, description: String, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(description) },
        modifier = Modifier.clickable(onClick = onClick),
    )
}

// ── Import ──────────────────────────────────────────────────────────────────

/** Import from a file or pasted text, with a dry run before anything is written. */
@Composable
fun ImportScreen(viewModel: ImportViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val pasted = rememberSecretFieldState()
    val password = rememberSecretFieldState()
    LaunchedEffect(state.result) {
        // A finished import needs neither secret again.
        if (state.result != null) password.clear()
    }
    TransferPage {
        TransferSection(
            title = "Choose what to import",
            description = "Pick an export file (up to 64 MB), or paste CSV, JSON or .env text.",
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { viewModel.chooseFile(preferOnePassword = true) }, enabled = !state.busy) {
                    Text("1Password file")
                }
                OutlinedButton(onClick = { viewModel.chooseFile() }, enabled = !state.busy) {
                    Text("Other file")
                }
            }
            SecretTextField(
                state = pasted,
                label = "Or paste the data here",
                multiline = true,
                enabled = !state.busy,
                modifier = Modifier.testTag(TransferTags.IMPORT_PASTE_FIELD),
            )
            OutlinedButton(
                onClick = {
                    val text = pasted.read()
                    pasted.clear()
                    viewModel.usePastedText(text)
                },
                enabled = !state.busy && !pasted.isEmpty,
            ) { Text("Use pasted data") }
            state.selection?.let { selection ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        "${selection.displayName} · ${selection.byteCount} bytes",
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = viewModel::clearSelection, enabled = !state.busy) { Text("Clear") }
                }
            }
        }

        TransferSection(title = "Options") {
            ChoiceSelector(
                label = "Source format",
                selected = state.format,
                options = ImportSourceFormat.entries,
                optionLabel = { it.label },
                onSelect = viewModel::selectFormat,
                enabled = !state.busy,
            )
            if (state.needsPassword) {
                SecretTextField(
                    state = password,
                    label = "File password",
                    enabled = !state.busy,
                    modifier = Modifier.testTag(TransferTags.IMPORT_PASSWORD_FIELD),
                )
            }
            ChoiceSelector(
                label = "Duplicates",
                selected = state.duplicatePolicy,
                options = ImportDuplicatePolicy.entries,
                optionLabel = { it.label },
                onSelect = viewModel::selectDuplicatePolicy,
                enabled = !state.busy,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(
                    onClick = { viewModel.preview(if (state.needsPassword) password.read() else null) },
                    enabled = state.canPreview,
                    modifier = Modifier.testTag(TransferTags.IMPORT_PREVIEW),
                ) { Text("Preview") }
                Button(
                    onClick = { viewModel.apply(if (state.needsPassword) password.read() else null) },
                    enabled = state.canApply,
                    modifier = Modifier.testTag(TransferTags.IMPORT_APPLY),
                ) { Text(state.preview?.let { "Import ${it.totalItems} items" } ?: "Import") }
            }
            if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        }

        state.errorMessage?.let { TransferNotice(it, tone = NoticeTone.Error, onDismiss = viewModel::dismissError) }
        state.preview?.let { preview ->
            if (preview.asksDestination) {
                ImportDestinationCard(preview, state.destinations, enabled = !state.busy) { source, target ->
                    viewModel.chooseDestination(source, target, if (state.needsPassword) password.read() else null)
                }
            }
            ImportPreviewCard(preview)
        }
        state.result?.let { result ->
            TransferNotice(result.headline)
            result.warnings.forEach { TransferNotice(it, tone = NoticeTone.Warning) }
        }
        if (state.suggestDeletingSource) TransferNotice(DELETE_SOURCE_TEXT, tone = NoticeTone.Warning)
    }
}

/** Asks where each vault in the file goes: a new vault or an existing one. */
@Composable
private fun ImportDestinationCard(
    preview: ImportPreviewSummary,
    destinations: Map<String, ImportTarget>,
    enabled: Boolean,
    onChoose: (String, ImportTarget) -> Unit,
) {
    TransferSection(
        title = "Choose where the items go",
        description = "Make a new vault or use one you have. Shared vaults are not offered.",
    ) {
        for (source in preview.sourceVaults) {
            ChoiceSelector(
                label = "${source.name} (${source.itemCount} items)",
                selected = destinations[source.name],
                options = preview.targets,
                optionLabel = {
                    when {
                        it == null -> "Choose a vault"
                        it.reference != null && it.reference == source.previousVault -> "${it.name} (imported here before)"
                        else -> it.name
                    }
                },
                onSelect = { target -> target?.let { onChoose(source.name, it) } },
                enabled = enabled,
            )
        }
    }
}

@Composable
private fun ImportPreviewCard(preview: ImportPreviewSummary) {
    TransferSection(
        title = "${preview.sourceLabel}: ${preview.totalItems} items",
        description = buildString {
            append("${preview.totalPasskeys} passkeys, ${preview.totalAttachments} attachments, ")
            append("${preview.conflictCount} possible duplicates.")
        },
    ) {
        preview.plannedVaults.forEach { Text(it, style = MaterialTheme.typography.bodySmall) }
        preview.conflicts.forEach { Text(it, style = MaterialTheme.typography.bodySmall) }
        if (preview.conflictCount > preview.conflicts.size) {
            Text("and ${preview.conflictCount - preview.conflicts.size} more", style = MaterialTheme.typography.bodySmall)
        }
        preview.warnings.forEach { TransferNotice(it, tone = NoticeTone.Warning) }
        TransferNotice(preview.securityReminder)
    }
}

// ── Backup ──────────────────────────────────────────────────────────────────

/** Save an encrypted backup to a file, or restore one from a file. */
@Composable
fun BackupScreen(viewModel: BackupViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val prompt by viewModel.prompt.collectAsStateWithLifecycle()
    val password = rememberSecretFieldState()
    val confirmation = rememberSecretFieldState()
    val restorePassword = rememberSecretFieldState()
    val busy = state.creating || state.restoring
    TransferPage {
        TransferSection(
            title = "Save an encrypted backup",
            description = "Everything in your vaults, sealed with a password you choose, saved to a file you pick. " +
                "Without the password the backup cannot be opened.",
        ) {
            SecretTextField(state = password, label = "Backup password (at least 8 characters)", enabled = !busy)
            SecretTextField(state = confirmation, label = "Backup password again", enabled = !busy)
            Button(
                onClick = {
                    val chosen = password.read()
                    val again = confirmation.read()
                    password.clear()
                    confirmation.clear()
                    viewModel.createBackup(chosen, again)
                },
                enabled = !busy && password.length >= MINIMUM_BACKUP_PASSWORD_LENGTH && !confirmation.isEmpty,
                modifier = Modifier.testTag(TransferTags.BACKUP_CREATE),
            ) { Text("Save backup to a file") }
            if (state.creating) LinearProgressIndicator(Modifier.fillMaxWidth())
            state.saved?.let { header ->
                TransferNotice("Backup saved. Created ${header.createdAt}${header.accountDid?.let { " for $it" } ?: ""}.")
            }
            if (state.savedWarnings.isNotEmpty()) {
                TransferNotice(
                    "This backup may be missing items. " + shownWarnings(state.savedWarnings).joinToString("\n"),
                    tone = NoticeTone.Warning,
                )
            }
        }

        TransferSection(
            title = "Restore a backup",
            description = "Choose a .dern-backup file, check what it is, then restore it with its password.",
        ) {
            OutlinedButton(onClick = viewModel::chooseBackupFile, enabled = !busy) { Text("Choose backup file") }
            state.selection?.let { selection ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(selection.displayName, style = MaterialTheme.typography.bodyMedium)
                        Text(
                            "Created ${selection.header.createdAt}" +
                                (selection.header.accountDid?.let { " · $it" } ?: ""),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    TextButton(onClick = viewModel::clearSelection, enabled = !busy) { Text("Clear") }
                }
                SecretTextField(state = restorePassword, label = "Backup password", enabled = !busy)
                ChoiceSelector(
                    label = "Duplicates",
                    selected = state.duplicatePolicy,
                    options = ImportDuplicatePolicy.entries,
                    optionLabel = { it.label },
                    onSelect = viewModel::selectDuplicatePolicy,
                    enabled = !busy,
                )
                Button(
                    onClick = {
                        val typed = restorePassword.read()
                        restorePassword.clear()
                        viewModel.restore(typed)
                    },
                    enabled = state.canRestore && !restorePassword.isEmpty,
                    modifier = Modifier.testTag(TransferTags.BACKUP_RESTORE),
                ) { Text("Restore") }
            }
            if (state.restoring) LinearProgressIndicator(Modifier.fillMaxWidth())
            state.restored?.let { result ->
                TransferNotice(result.headline)
                result.warnings.forEach { TransferNotice(it, tone = NoticeTone.Warning) }
            }
        }

        state.errorMessage?.let { TransferNotice(it, tone = NoticeTone.Error, onDismiss = viewModel::dismissError) }
    }
    TransferPromptDialog(prompt, onConfirm = viewModel::answerPrompt, onDismiss = viewModel::dismissPrompt)
}

// ── Plaintext export ────────────────────────────────────────────────────────

/**
 * Export every item, unencrypted, to a file the user picks. The export's
 * contents are never shown: they go from Rust to the file.
 */
@Composable
fun PlaintextExportScreen(viewModel: PlaintextExportViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val prompt by viewModel.prompt.collectAsStateWithLifecycle()
    TransferPage {
        TransferNotice(
            "A plaintext export is not encrypted. Anyone who gets the file can read every password in it.",
            tone = NoticeTone.Warning,
        )
        TransferSection(title = "Format") {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PlaintextFormat.entries.forEach { format ->
                    FilterChip(
                        selected = state.format == format,
                        onClick = { viewModel.selectFormat(format) },
                        label = { Text(format.label) },
                        enabled = !state.busy,
                    )
                }
            }
            if (state.format == PlaintextFormat.Csv) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag(TransferTags.EXACT_CSV)
                        .toggleable(
                            value = state.exactCsv,
                            enabled = !state.busy,
                            role = Role.Switch,
                            onValueChange = viewModel::setExactCsv,
                        )
                        .padding(vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("Exact CSV values", style = MaterialTheme.typography.bodyLarge)
                        Text(
                            "Only for moving to another password manager. Off, cells a spreadsheet " +
                                "would run as formulas are made safe.",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    Switch(checked = state.exactCsv, onCheckedChange = null, enabled = !state.busy)
                }
            }
            Button(
                onClick = viewModel::requestExport,
                enabled = !state.busy,
                modifier = Modifier.testTag(TransferTags.PLAINTEXT_EXPORT),
            ) { Text("Export to a file") }
            if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (state.saved) {
            TransferNotice("Export saved. Delete the file as soon as you no longer need it.")
        }
        state.securityWarning?.let { TransferNotice(it, tone = NoticeTone.Warning) }
        state.errorMessage?.let { TransferNotice(it, tone = NoticeTone.Error, onDismiss = viewModel::dismissError) }
    }
    if (state.acknowledging) {
        RiskAcknowledgementDialog(
            title = "Export passwords unencrypted?",
            consequences = PLAINTEXT_EXPORT_CONSEQUENCES,
            onConfirm = viewModel::export,
            onDismissRequest = viewModel::cancelAcknowledgement,
            confirmLabel = "Choose file",
        )
    }
    TransferPromptDialog(prompt, onConfirm = viewModel::answerPrompt, onDismiss = viewModel::dismissPrompt)
}

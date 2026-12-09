package academy.rawkode.dern.ui

import android.graphics.BitmapFactory
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.RestoreFromTrash
import androidx.compose.material.icons.filled.Sync
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.VaultSummary
import java.text.DateFormat
import java.util.Date

internal fun formatUnixSeconds(secs: ULong): String =
    DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT)
        .format(Date(secs.toLong() * 1000L))

/** Version history timeline, field-by-field diff viewer, and 1-tap restore. */
@Composable
internal fun ItemHistoryScreen(vm: DernViewModel, vault: VaultSummary, name: String) {
    val versions = vm.itemHistory
    var selectedFrom by remember(versions) {
        mutableStateOf(versions.getOrNull(1)?.version)
    }
    var selectedTo by remember(versions) {
        mutableStateOf(versions.firstOrNull()?.version)
    }
    var confirmRestore by remember { mutableStateOf<ItemHistoryVersion?>(null) }

    Form {
        Text(
            "${versions.size} verified version${if (versions.size == 1) "" else "s"}",
            style = MaterialTheme.typography.titleMedium,
        )
        if (versions.size >= 2) {
            SectionHeader("Compare versions")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                VersionDropdown("From", selectedFrom, versions) { v ->
                    selectedFrom = v
                    val to = selectedTo
                    if (to != null && v != to) vm.loadVersionDiff(vault, name, v, to)
                }
                VersionDropdown("To", selectedTo, versions) { v ->
                    selectedTo = v
                    val from = selectedFrom
                    if (from != null && v != from) vm.loadVersionDiff(vault, name, from, v)
                }
            }
            if (vm.itemDiff.isEmpty()) {
                Text(
                    "No field differences between selected versions.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                vm.itemDiff.forEach { diff -> DiffRow(diff) }
            }
        }

        HorizontalDivider()
        SectionHeader("Timeline")
        versions.forEachIndexed { idx, ver ->
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Filled.History, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text(
                            "v${ver.version}" + if (idx == 0) " (current)" else "",
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.weight(1f),
                        )
                        Text(
                            formatUnixSeconds(ver.updatedAt),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Text(
                        "${ver.name} · ${kindLabel(ver.kind)} · by ${ver.authorDevice}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (idx > 0 && vault.role != "reader") {
                        OutlinedButton(onClick = { confirmRestore = ver }) {
                            Text("Restore v${ver.version}")
                        }
                    }
                }
            }
        }
    }

    confirmRestore?.let { target ->
        AlertDialog(
            onDismissRequest = { confirmRestore = null },
            title = { Text("Restore v${target.version}?") },
            text = { Text("Creates a new current version of \"${target.name}\" with the contents from v${target.version}.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmRestore = null
                    vm.restoreItemVersion(vault, name, target.version)
                }) { Text("Restore") }
            },
            dismissButton = {
                TextButton(onClick = { confirmRestore = null }) { Text("Cancel") }
            },
        )
    }
}

@Composable
private fun VersionDropdown(
    label: String,
    selected: ULong?,
    versions: List<ItemHistoryVersion>,
    onSelect: (ULong) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = MaterialTheme.typography.labelMedium)
        TextButton(onClick = { open = true }) {
            Text(selected?.let { "v$it" } ?: "—", fontFamily = FontFamily.Monospace)
        }
        androidx.compose.material3.DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            versions.forEach { v ->
                androidx.compose.material3.DropdownMenuItem(
                    text = { Text("v${v.version}") },
                    onClick = {
                        open = false
                        onSelect(v.version)
                    },
                )
            }
        }
    }
}

@Composable
private fun DiffRow(diff: ItemVersionDiffEntry) {
    var revealed by remember(diff) { mutableStateOf(!diff.secret) }
    fun mask(s: String?): String = when {
        s == null -> "—"
        revealed -> s
        else -> "••••••••"
    }
    Surface(
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("${diff.key} (${diff.change})", style = MaterialTheme.typography.labelLarge)
                diff.oldValue?.let {
                    Text("- ${mask(it)}", color = MaterialTheme.colorScheme.error, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                }
                diff.newValue?.let {
                    Text("+ ${mask(it)}", color = MaterialTheme.colorScheme.primary, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                }
            }
            if (diff.secret) {
                IconButton(onClick = { revealed = !revealed }) {
                    Icon(
                        if (revealed) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                        contentDescription = if (revealed) "Hide secret diff" else "Show secret diff",
                    )
                }
            }
        }
    }
}

/** Cross-vault Trash & Archive management screen. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun TrashArchiveScreen(vm: DernViewModel) {
    var showTrash by remember { mutableStateOf(true) }
    var confirmPurge by remember { mutableStateOf<Pair<String, String>?>(null) }

    Column(Modifier.fillMaxSize()) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        ) {
            FilterChip(
                selected = showTrash,
                onClick = { showTrash = true },
                label = { Text("Trash (${vm.allTrashedItems.size})") },
            )
            FilterChip(
                selected = !showTrash,
                onClick = { showTrash = false },
                label = { Text("Archive (${vm.allArchivedItems.size})") },
            )
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (showTrash) {
                if (vm.allTrashedItems.isEmpty()) {
                    item { Text("Trash is empty.", color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                items(vm.allTrashedItems, key = { it.vault + "\n" + it.item.itemId }) { entry ->
                    val vault = vm.vaults.find { it.reference == entry.vault }
                    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
                        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(entry.item.name, style = MaterialTheme.typography.titleMedium)
                            Text("${kindLabel(entry.item.kind)} · ${entry.vaultName}", style = MaterialTheme.typography.bodySmall)
                            if (vault != null && vault.role != "reader") {
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    OutlinedButton(onClick = { vm.restoreTrashedItem(vault, entry.item.itemId) }) {
                                        Icon(Icons.Filled.RestoreFromTrash, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("Restore")
                                    }
                                    TextButton(onClick = { confirmPurge = entry.vault to entry.item.itemId }) {
                                        Icon(Icons.Filled.DeleteForever, contentDescription = null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(4.dp))
                                        Text("Purge", color = MaterialTheme.colorScheme.error)
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                if (vm.allArchivedItems.isEmpty()) {
                    item { Text("No archived items.", color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                items(vm.allArchivedItems, key = { it.vault + "\n" + it.item.itemId }) { entry ->
                    Card(
                        onClick = { vm.openVaultItem(entry) },
                        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
                    ) {
                        Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Filled.Archive, contentDescription = null)
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(entry.item.name, style = MaterialTheme.typography.titleMedium)
                                Text("${kindLabel(entry.item.kind)} · ${entry.vaultName}", style = MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                }
            }
        }
    }

    confirmPurge?.let { (vaultRef, itemId) ->
        val vault = vm.vaults.find { it.reference == vaultRef }
        AlertDialog(
            onDismissRequest = { confirmPurge = null },
            title = { Text("Permanently delete?") },
            text = { Text("This purges the item from Trash into an irreversible tombstone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmPurge = null
                    if (vault != null) vm.purgeTrashedItem(vault, itemId)
                }) { Text("Delete forever") }
            },
            dismissButton = {
                TextButton(onClick = { confirmPurge = null }) { Text("Cancel") }
            },
        )
    }
}

/** Offline Write Queue & Concurrent Conflict Resolver screen. */
@Composable
internal fun OutboxScreen(vm: DernViewModel) {
    Form {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Filled.CloudOff, contentDescription = null)
            Spacer(Modifier.width(12.dp))
            Text("Offline Outbox (${vm.pendingWrites.size})", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
            Button(enabled = !vm.busy && vm.pendingWrites.isNotEmpty(), onClick = vm::flushOutbox) {
                Icon(Icons.Filled.Sync, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Sync all")
            }
        }
        vm.outboxFlush?.let { summary ->
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    "Last sync: ${summary.syncedCount} synced, ${summary.conflictCount} conflicts, ${summary.deferredCount} deferred.",
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.padding(12.dp),
                )
            }
        }

        if (vm.pendingWrites.isEmpty()) {
            Text("No pending offline writes.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        } else {
            vm.pendingWrites.forEach { pw ->
                Card(
                    colors = CardDefaults.cardColors(
                        containerColor = if (pw.conflict != null) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.surfaceContainerLow,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("${pw.itemName} (${pw.opKind})", fontWeight = FontWeight.SemiBold)
                        Text("${pw.vaultName} · queued ${formatUnixSeconds(pw.createdAt)}", style = MaterialTheme.typography.bodySmall)
                        pw.conflict?.let { reason ->
                            Text("Conflict: $reason", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = { vm.resolveOutboxConflict(pw.id, keepLocal = true) }) {
                                    Text("Keep mine")
                                }
                                OutlinedButton(onClick = { vm.resolveOutboxConflict(pw.id, keepLocal = false) }) {
                                    Text("Keep remote")
                                }
                            }
                        } ?: OutlinedButton(onClick = { vm.dropPendingWrite(pw.id) }) {
                            Text("Discard queued edit")
                        }
                    }
                }
            }
        }

        if (vm.vaultConflicts.isNotEmpty()) {
            HorizontalDivider()
            SectionHeader("Vault Multi-Writer Conflicts")
            vm.vaultConflicts.forEach { conflict ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Filled.Warning, contentDescription = null)
                            Spacer(Modifier.width(8.dp))
                            Text(conflict.itemName, fontWeight = FontWeight.SemiBold)
                        }
                        conflict.branches.forEach { b ->
                            Surface(
                                shape = MaterialTheme.shapes.small,
                                color = MaterialTheme.colorScheme.surface,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        "v${b.version} by ${b.authorDevice} · ${formatUnixSeconds(b.updatedAt)}" +
                                            if (b.isWinner) " (current winner)" else "",
                                        style = MaterialTheme.typography.labelMedium,
                                    )
                                    Text("${b.fields.size} fields", style = MaterialTheme.typography.bodySmall)
                                    OutlinedButton(onClick = {
                                        vm.resolveVaultConflict(conflict.vault, conflict.itemId, b.digestHex)
                                    }) { Text("Choose this version") }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Secure in-app attachment preview (images and text) with SAF save-as export. */
@Composable
internal fun AttachmentPreviewDialog(
    attachment: AttachmentSummary,
    bytes: ByteArray,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val saveLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument(attachment.mimeType.ifBlank { "application/octet-stream" }),
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.openOutputStream(uri)?.use { it.write(bytes) }
            }
        }
    }

    val isImage = attachment.mimeType.startsWith("image/", ignoreCase = true)
    val bitmap = remember(bytes, isImage) {
        if (isImage) runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size) }.getOrNull() else null
    }
    val textPreview = remember(bytes, isImage) {
        if (!isImage && bytes.size <= 512 * 1024 && (
                attachment.mimeType.startsWith("text/", ignoreCase = true) ||
                    attachment.mimeType.contains("json", ignoreCase = true) ||
                    attachment.mimeType.contains("xml", ignoreCase = true)
                )
        ) {
            runCatching { bytes.decodeToString() }.getOrNull()
        } else {
            null
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.AttachFile, contentDescription = null, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(8.dp))
                Text(attachment.filename, maxLines = 1)
            }
        },
        text = {
            Column(
                Modifier
                    .heightIn(max = 380.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    "${attachment.mimeType} · ${attachment.sizeBytes} bytes",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                when {
                    bitmap != null -> Image(
                        bitmap = bitmap.asImageBitmap(),
                        contentDescription = attachment.filename,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    textPreview != null -> SelectionContainer {
                        Text(textPreview, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                    }
                    else -> Text("Binary attachment (${attachment.sizeBytes} bytes). Use Save copy to export.")
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { saveLauncher.launch(attachment.filename) }) { Text("Save copy") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Close") }
        },
    )
}

package academy.rawkode.dern.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PersonRemove
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.SharingDialog
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.VaultSummary
import java.text.DateFormat
import java.util.Date

/** How long a share can last, in seconds; null is until removed. */
private val EXPIRIES: List<Pair<String, ULong?>> = listOf(
    "Until removed" to null,
    "1 hour" to 3_600uL,
    "1 day" to 86_400uL,
    "7 days" to 604_800uL,
    "30 days" to 2_592_000uL,
)

/** Groups a 64-digit fingerprint into blocks of four, four blocks a line. */
fun groupFingerprint(fingerprint: String): String =
    fingerprint.uppercase().chunked(4).chunked(4).joinToString("\n") { it.joinToString(" ") }

/** A vault's members, with the owner's tools. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun MembersScreen(vm: DernViewModel, vault: VaultSummary) {
    val sharing = vm.sharing
    val owner = vault.role == "owner"
    var sharingWith by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<MemberInfo?>(null) }
    LazyColumn(Modifier.fillMaxSize()) {
        item {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Your role: ${vault.role.ifEmpty { "none" }}", style = MaterialTheme.typography.bodyMedium)
                if (owner) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { sharingWith = true }) { Text("Share") }
                        OutlinedButton(onClick = { sharing.rotate(vault) }) { Text("Rotate key") }
                        OutlinedButton(onClick = { sharing.sweep(vault) }) { Text("Remove expired") }
                    }
                }
            }
            HorizontalDivider()
        }
        items(sharing.members, key = { it.did }) { member ->
            MemberRow(member, canRemove = owner && !member.me) { removing = member }
        }
    }
    if (sharingWith) {
        ShareDialog(
            title = "Share ${vault.name}",
            roles = listOf("reader", "writer", "owner"),
            onDismiss = { sharingWith = false },
        ) { account, role, expiresIn ->
            sharingWith = false
            sharing.shareVault(vault, account, role, expiresIn)
        }
    }
    removing?.let { member ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove ${member.did}?") },
            text = {
                Text(
                    "The vault's key is rotated so they cannot read anything new. " +
                        "Items they could read are flagged: change those secrets where they are used.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    sharing.removeMember(vault, member.did)
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun MemberRow(member: MemberInfo, canRemove: Boolean, onRemove: () -> Unit) {
    val until = member.expiresAt?.let { at ->
        val date = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT)
            .format(Date(at.toLong() * 1000))
        if (member.expired) "expired $date" else "until $date"
    }
    ListItem(
        headlineContent = { Text(if (member.me) "${member.did} (you)" else member.did, maxLines = 1) },
        supportingContent = {
            Text(listOfNotNull(member.role, until, if (member.confirmed) null else "fingerprint not confirmed").joinToString(" · "))
        },
        leadingContent = {
            if (member.confirmed) Icon(Icons.Filled.Verified, contentDescription = "Confirmed")
        },
        trailingContent = {
            if (canRemove) {
                IconButton(onClick = onRemove) { Icon(Icons.Filled.PersonRemove, contentDescription = "Remove") }
            }
        },
    )
    HorizontalDivider()
}

/** Asks who to share with, with which role and for how long. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ShareDialog(
    title: String,
    roles: List<String>,
    onDismiss: () -> Unit,
    onShare: (account: String, role: String, expiresIn: ULong?) -> Unit,
) {
    var account by remember { mutableStateOf("") }
    var role by remember { mutableStateOf(roles.first()) }
    var expiry by remember { mutableStateOf(EXPIRIES.first()) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = account,
                    onValueChange = { account = it },
                    label = { Text("Handle or DID") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("Role", style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    roles.forEach { r ->
                        FilterChip(selected = role == r, onClick = { role = r }, label = { Text(r) })
                    }
                }
                Text("For", style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    EXPIRIES.forEach { e ->
                        FilterChip(selected = expiry == e, onClick = { expiry = e }, label = { Text(e.first) })
                    }
                }
                if (expiry.second != null) {
                    Text(
                        "Access ends when an owner next removes expired members.",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(enabled = account.isNotBlank(), onClick = { onShare(account.trim(), role, expiry.second) }) {
                Text("Next")
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Creates a vault. */
@Composable
fun NewVaultDialog(onDismiss: () -> Unit, onCreate: (name: String, personal: Boolean) -> Unit) {
    var name by remember { mutableStateOf("") }
    var personal by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("New vault") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Name") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Personal")
                        Text("Can never be shared.", style = MaterialTheme.typography.bodySmall)
                    }
                    Switch(checked = personal, onCheckedChange = { personal = it })
                }
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank(), onClick = { onCreate(name.trim(), personal) }) { Text("Create") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Joins a vault by the reference its owner sent. */
@Composable
fun JoinVaultDialog(onDismiss: () -> Unit, onJoin: (reference: String) -> Unit) {
    var reference by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Join a vault") },
        text = {
            OutlinedTextField(
                value = reference,
                onValueChange = { reference = it },
                label = { Text("at:space/… reference") },
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            TextButton(enabled = reference.isNotBlank(), onClick = { onJoin(reference.trim()) }) { Text("Next") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** The dialogs the sharing flows raise: fingerprint checks and invites. */
@Composable
fun SharingDialogs(vm: DernViewModel) {
    val context = LocalContext.current
    when (val dialog = vm.sharing.dialog) {
        null -> {}
        is SharingDialog.Compare -> AlertDialog(
            onDismissRequest = vm.sharing::dismiss,
            title = { Text(if (dialog.joining) "Check the owner's fingerprint" else "Check their fingerprint") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(dialog.check.did, style = MaterialTheme.typography.bodySmall)
                    Text(
                        "Ask them to open Account in Dern (or run `dern anchor`) and read their " +
                            "fingerprint to you in person or over a call. Only go on if every block matches.",
                    )
                    SelectionContainer {
                        Text(groupFingerprint(dialog.check.fingerprint), fontFamily = FontFamily.Monospace)
                    }
                }
            },
            confirmButton = { TextButton(onClick = dialog.onMatch) { Text("They match") } },
            dismissButton = { TextButton(onClick = vm.sharing::dismiss) { Text("They don't") } },
        )
        is SharingDialog.Invite -> AlertDialog(
            onDismissRequest = vm.sharing::dismiss,
            title = { Text("Shared") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Send ${dialog.did} the reference below. When they join, they check your fingerprint.")
                    SelectionContainer { Text(dialog.invite.reference, fontFamily = FontFamily.Monospace) }
                    Text("Your fingerprint", style = MaterialTheme.typography.labelLarge)
                    Text(
                        groupFingerprint(dialog.invite.anchor.substringAfter('#')),
                        fontFamily = FontFamily.Monospace,
                    )
                }
            },
            confirmButton = { TextButton(onClick = { sendInvite(context, dialog.invite.reference) }) { Text("Send") } },
            dismissButton = {
                TextButton(onClick = {
                    copyPlain(context, dialog.invite.reference)
                    vm.sharing.dismiss()
                }) { Text("Copy and close") }
            },
        )
    }
}

private fun sendInvite(context: Context, reference: String) {
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_TEXT, "I've shared a Dern vault with you. Join it with:\n$reference")
    }
    context.startActivity(Intent.createChooser(send, "Send the vault reference"))
}

private fun copyPlain(context: Context, value: String) {
    context.getSystemService(ClipboardManager::class.java)
        .setPrimaryClip(ClipData.newPlainText("Vault reference", value))
}

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.ui.text.DernTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.window.DernAlertDialog
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** Texts and tags of the vault dialogs, shared with the tests. */
object VaultDialogTexts {
    const val CREATE_TITLE = "Create vault"
    const val CREATE_CONFIRM = "Create"
    const val NAME_LABEL = "Vault name"
    const val PERSONAL_LABEL = "Personal only (cannot be shared)"
    const val JOIN_TITLE = "Join shared vault"
    const val REFERENCE_LABEL = "Vault reference (at:space/…)"
    const val CHECK_OWNER = "Check owner"
    const val COMPARE_TEXT =
        "Compare this fingerprint with the one the owner sees in Account, in person or over a channel you trust. " +
            "Join only if they match."
    const val CONFIRMED_TEXT = "You confirmed this owner before. The fingerprint should still match."
    const val CONFIRM_JOIN = "Fingerprints match, join"
    const val CANCEL = "Cancel"
    const val FINGERPRINT_TAG = "join-vault-fingerprint"
    const val OWNER_TAG = "join-vault-owner"
    const val COMPARE_CODE_INSTEAD = "Compare a code instead"
    const val CODE_TITLE = "Confirm the owner with a code"
    const val CODE_REAUTH_TEXT =
        "Confirm it is you. Dern then exchanges a six-digit code with the owner, who must start the " +
            "same check naming your account."
    const val CODE_WAITING_TEXT =
        "Ask the owner to confirm you too, in a call or in person: in Dern on their computer, " +
            "dern contacts verify with your account. A code appears here once they start."
    const val CODE_COMPARE_TEXT =
        "Read this code to the owner, or listen to theirs. Confirm only if they see exactly the same code."
    const val CODES_MATCH = "Codes match"
    const val CODES_DIFFER = "They differ"
    const val CODE_TAG = "join-vault-owner-code"
}

/** Create vault: a name and the "Personal only" switch. */
@Composable
internal fun CreateVaultDialog(
    busy: Boolean,
    onCreate: (name: String, personal: Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var personal by remember { mutableStateOf(false) }
    DernAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(VaultDialogTexts.CREATE_TITLE) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                DernTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = VaultDialogTexts.NAME_LABEL,
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(VaultDialogTexts.PERSONAL_LABEL, modifier = Modifier.weight(1f))
                    Switch(checked = personal, onCheckedChange = { personal = it }, enabled = !busy)
                }
            }
        },
        confirmButton = {
            Button(onClick = { onCreate(name, personal) }, enabled = !busy && name.isNotBlank()) {
                Text(VaultDialogTexts.CREATE_CONFIRM)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !busy) { Text(VaultDialogTexts.CANCEL) }
        },
    )
}

/**
 * Join shared vault, in two steps: the reference, then the owner's DID
 * and root key fingerprint, which the user compares before anything joins.
 * The reference field keeps the keyboard from learning it.
 */
@Composable
internal fun JoinVaultDialog(
    reference: String,
    owner: AccountCheck?,
    busy: Boolean,
    onCheckOwner: (reference: String) -> Unit,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    onCompareCode: () -> Unit = {},
) {
    var typed by remember { mutableStateOf(reference) }
    DernAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        // A stray tap must not dismiss the comparison half-way.
        dismissOnClickOutside = false,
        title = { Text(VaultDialogTexts.JOIN_TITLE) },
        text = {
            if (owner == null) {
                TechnicalTextField(
                    value = typed,
                    onValueChange = { typed = it },
                    label = VaultDialogTexts.REFERENCE_LABEL,
                    noLearning = true,
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Owner", style = MaterialTheme.typography.labelMedium)
                    Text(owner.did, modifier = Modifier.testTag(VaultDialogTexts.OWNER_TAG))
                    Text("Root key fingerprint", style = MaterialTheme.typography.labelMedium)
                    Text(
                        owner.fingerprint,
                        fontFamily = FontFamily.Monospace,
                        modifier = Modifier.testTag(VaultDialogTexts.FINGERPRINT_TAG),
                    )
                    Text(
                        if (owner.confirmed) VaultDialogTexts.CONFIRMED_TEXT else VaultDialogTexts.COMPARE_TEXT,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        },
        confirmButton = {
            if (owner == null) {
                Button(onClick = { onCheckOwner(typed) }, enabled = !busy && typed.isNotBlank()) {
                    Text(VaultDialogTexts.CHECK_OWNER)
                }
            } else {
                Button(onClick = onConfirm, enabled = !busy) { Text(VaultDialogTexts.CONFIRM_JOIN) }
            }
        },
        dismissButton = {
            Row {
                if (owner != null && !owner.confirmed) {
                    TextButton(onClick = onCompareCode, enabled = !busy) { Text(VaultDialogTexts.COMPARE_CODE_INSTEAD) }
                }
                TextButton(onClick = onDismiss, enabled = !busy) { Text(VaultDialogTexts.CANCEL) }
            }
        },
    )
}

/**
 * The code comparison with a vault's owner: while the exchange waits for
 * them, then the six-digit code with "Codes match" and "They differ" as the
 * only answers. Back and a tap outside do not dismiss it; a lock or the
 * timeout refuses the code.
 */
@Composable
internal fun OwnerCodeDialog(
    owner: String,
    approval: PendingApproval?,
    onCancel: () -> Unit,
) {
    DernAlertDialog(
        onDismissRequest = {},
        dismissOnBackPress = false,
        dismissOnClickOutside = false,
        title = { Text(VaultDialogTexts.CODE_TITLE) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(owner, style = MaterialTheme.typography.labelMedium)
                if (approval == null) {
                    Text(VaultDialogTexts.CODE_WAITING_TEXT)
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                } else {
                    Text(VaultDialogTexts.CODE_COMPARE_TEXT)
                    Text(
                        text = approval.prompt.code,
                        style = MaterialTheme.typography.headlineMedium,
                        fontFamily = FontFamily.Monospace,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().testTag(VaultDialogTexts.CODE_TAG),
                    )
                }
            }
        },
        confirmButton = {
            if (approval != null) {
                Button(onClick = approval::approve) { Text(VaultDialogTexts.CODES_MATCH) }
            }
        },
        dismissButton = {
            if (approval != null) {
                TextButton(onClick = approval::reject) { Text(VaultDialogTexts.CODES_DIFFER) }
            } else {
                TextButton(onClick = onCancel) { Text(VaultDialogTexts.CANCEL) }
            }
        },
    )
}

package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.reauthentication.RiskAcknowledgementDialog
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

/** Test tags and labels of the Passkeys screen. */
object PasskeysTags {
    const val LIST = "passkeys-list"
    const val CREATE = "passkeys-create"
    const val IMPORT = "passkeys-import"
    const val EXPORT = "passkeys-export"
    const val MESSAGE = "passkeys-message"
    const val TRANSFER = "passkeys-transfer"
}

/** The title of the export dialogs, and the system prompt's. */
const val EXPORT_TITLE = "Export passkeys"

/** What the risk dialog says a CXF export exposes, before its box. */
val EXPORT_CONSEQUENCES = listOf(
    "The file holds every passkey with its private key, unencrypted (FIDO CXF).",
    "Anyone who gets the file can sign in to these sites as you.",
    "Dern writes it only to the file you choose next. A cloud location uploads it in clear.",
)

/** The label of the paste field in the Import dialog. */
const val CXF_PASTE_LABEL = "CXF JSON"

/**
 * The Passkeys screen over [viewModel]. With [transfers] it also offers to
 * bring passkeys in from another app; [onOpenReceived] opens the screen that
 * sorts the ones that wait into vaults.
 */
@Composable
fun PasskeysScreen(
    viewModel: PasskeysViewModel,
    modifier: Modifier = Modifier,
    transfers: PasskeyTransfers? = null,
    onOpenReceived: () -> Unit = {},
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    // Back from another screen, which may have saved some.
    LaunchedEffect(viewModel) { if (!viewModel.state.value.loading) viewModel.refresh() }
    PasskeysContent(
        state = state,
        actions = viewModel,
        transfers = transfers,
        onOpenReceived = onOpenReceived,
        modifier = modifier,
    )
}

@Composable
private fun PasskeysContent(
    state: PasskeysUiState,
    actions: PasskeysViewModel,
    transfers: PasskeyTransfers?,
    onOpenReceived: () -> Unit,
    modifier: Modifier,
) {
    val transfer = transfers?.state?.collectAsStateWithLifecycle()?.value
    val snackbars = LocalSnackbarHostState.current
    val message = state.message
    LaunchedEffect(message, snackbars) {
        if (message != null && snackbars != null) {
            snackbars.showSnackbar(message)
            actions.messageShown()
        }
    }
    LazyColumn(
        modifier = modifier.fillMaxSize().testTag(PasskeysTags.LIST),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
    ) {
        item {
            Column(Modifier.padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Button(
                    onClick = actions::startCreate,
                    enabled = !state.busy && state.vaults.isNotEmpty(),
                    modifier = Modifier.testTag(PasskeysTags.CREATE),
                ) {
                    Icon(DernIcons.Add, contentDescription = null, modifier = Modifier.padding(end = 8.dp).size(18.dp))
                    Text("Create passkey")
                }
                if (message != null && snackbars == null) {
                    Text(message, modifier = Modifier.testTag(PasskeysTags.MESSAGE))
                }
                state.loadError?.let { Callout(it, tone = CalloutTone.Danger) }
                if (transfer is PasskeyTransferState.Ended) {
                    Callout(
                        transfer.message,
                        tone = CalloutTone.Danger,
                        action = { TextButton(onClick = { transfers?.acknowledge() }) { Text("OK") } },
                    )
                }
            }
        }
        when {
            state.loading && state.passkeys.isEmpty() -> item {
                Box(Modifier.fillMaxWidth().padding(32.dp), Alignment.Center) { CircularProgressIndicator() }
            }
            state.passkeys.isEmpty() -> item {
                EmptyState(
                    icon = DernIcons.Fingerprint,
                    title = "No passkeys yet",
                    text = "Sites you sign up to with Dern, created or imported passkeys appear here.",
                )
            }
            else -> itemsIndexed(
                state.passkeys,
                key = { _, it -> it.vault + "/" + it.itemId + "/" + it.credentialIdB64 },
            ) { index, passkey ->
                PasskeyRow(
                    passkey,
                    shape = groupShape(index, state.passkeys.size),
                    enabled = !state.busy,
                    onDelete = { actions.startDelete(passkey) },
                )
            }
        }
        item {
            DernGroup(Modifier.padding(top = 20.dp), title = "Move passkeys") {
                if (transfers != null) {
                    val waiting = (transfer as? PasskeyTransferState.Waiting)?.count
                    DernRow(
                        title = "From another password manager",
                        subtitle = when (waiting) {
                            null -> "Such as 1Password. Choose a vault for each passkey before anything is saved."
                            1 -> "1 passkey is waiting for a vault"
                            else -> "$waiting passkeys are waiting for a vault"
                        },
                        subtitleMaxLines = 3,
                        enabled = !state.busy && state.vaults.isNotEmpty(),
                        onClick = if (waiting == null) transfers::start else onOpenReceived,
                        modifier = Modifier.testTag(PasskeysTags.TRANSFER),
                        leading = { RowIcon(DernIcons.Fingerprint) },
                    )
                }
                DernRow(
                    title = "Import from a file",
                    subtitle = "From another app's CXF file",
                    enabled = !state.busy && state.vaults.isNotEmpty(),
                    onClick = actions::startImport,
                    modifier = Modifier.testTag(PasskeysTags.IMPORT),
                    leading = { RowIcon(DernIcons.Download) },
                )
                DernRow(
                    title = "Export to a file",
                    subtitle = "To a CXF file you save. It is never shown on screen or copied.",
                    enabled = !state.busy && state.passkeys.isNotEmpty(),
                    onClick = actions::startExport,
                    modifier = Modifier.testTag(PasskeysTags.EXPORT),
                    leading = { RowIcon(DernIcons.Upload) },
                )
            }
        }
    }
    PasskeysDialogs(state, actions)
}

@Composable
private fun PasskeyRow(passkey: PasskeySummary, shape: Shape, enabled: Boolean, onDelete: () -> Unit) {
    val attached = if (passkey.attached) " · on ${passkey.itemName}" else ""
    DernRow(
        title = passkey.rpId,
        subtitle = "${passkey.userName} · ${passkey.vaultName}$attached",
        shape = shape,
        leading = { ItemIcon(title = passkey.rpId) },
        action = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                AlgorithmBadge(PasskeyAlgorithm.labelOf(passkey.algorithm))
                IconButton(onClick = onDelete, enabled = enabled) {
                    Icon(DernIcons.Delete, contentDescription = "Delete passkey for ${passkey.rpId}")
                }
            }
        },
    )
}

@Composable
private fun AlgorithmBadge(label: String) {
    Surface(
        color = MaterialTheme.colorScheme.secondaryContainer,
        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        shape = MaterialTheme.shapes.small,
    ) {
        Text(
            label,
            style = MaterialTheme.typography.labelSmall,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
        )
    }
}

@Composable
private fun PasskeysDialogs(state: PasskeysUiState, actions: PasskeysViewModel) {
    when (val dialog = state.dialog) {
        null -> Unit
        is PasskeysDialog.Create -> CreatePasskeyDialog(
            vaults = state.vaults,
            busy = state.busy,
            error = dialog.error,
            onCreate = actions::create,
            onDismissRequest = actions::dismissDialog,
        )
        is PasskeysDialog.ConfirmDelete -> ConfirmDialog(
            title = "Delete this passkey?",
            message = "${dialog.passkey.userName} on ${dialog.passkey.rpId} is removed from " +
                "${dialog.passkey.vaultName}. The site will no longer accept it.",
            confirmLabel = "Delete",
            destructive = true,
            confirmEnabled = !state.busy,
            onConfirm = actions::confirmDelete,
            onDismissRequest = actions::dismissDialog,
        )
        is PasskeysDialog.ReauthenticateDelete -> ReauthenticationDialog(
            title = "Delete a passkey",
            message = "Confirm it is you to delete the passkey for ${dialog.passkey.rpId}.",
            passphraseRequired = dialog.passphraseRequired,
            confirmLabel = "Delete",
            errorMessage = dialog.error,
            busy = state.busy,
            onConfirm = actions::delete,
            onDismissRequest = actions::dismissDialog,
        )
        PasskeysDialog.ExportRisk -> RiskAcknowledgementDialog(
            title = EXPORT_TITLE,
            consequences = EXPORT_CONSEQUENCES,
            onConfirm = actions::acknowledgeExportRisk,
            onDismissRequest = actions::dismissDialog,
        )
        is PasskeysDialog.ReauthenticateExport -> ReauthenticationDialog(
            title = EXPORT_TITLE,
            message = "Confirm it is you, then choose where to save the file.",
            passphraseRequired = dialog.passphraseRequired,
            confirmLabel = "Choose file",
            errorMessage = dialog.error,
            busy = state.busy,
            onConfirm = actions::export,
            onDismissRequest = actions::dismissDialog,
        )
        is PasskeysDialog.Import -> ImportDialog(
            vaults = state.vaults,
            busy = state.busy,
            error = dialog.error,
            onImportFile = actions::importFile,
            onImportPasted = actions::importPasted,
            onDismissRequest = actions::dismissDialog,
        )
    }
}

@Composable
private fun CreatePasskeyDialog(
    vaults: List<VaultChoice>,
    busy: Boolean,
    error: String?,
    onCreate: (PasskeyCreation) -> Unit,
    onDismissRequest: () -> Unit,
) {
    var vault by remember { mutableStateOf(vaults.firstOrNull()) }
    var rpId by remember { mutableStateOf("") }
    var userName by remember { mutableStateOf("") }
    var algorithm by remember { mutableStateOf(PasskeyAlgorithm.Default) }
    val chosenVault = vault
    DernAlertDialog(
        onDismissRequest = onDismissRequest,
        dismissOnClickOutside = false,
        title = { Text("Create passkey") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ChoiceField(
                    label = "Vault",
                    selected = chosenVault?.name ?: "Choose a vault",
                    choices = vaults,
                    choiceLabel = VaultChoice::name,
                    enabled = !busy,
                    onChoose = { vault = it },
                )
                TechnicalTextField(
                    value = rpId,
                    onValueChange = { rpId = it },
                    label = "Site (relying party ID)",
                    keyboardType = KeyboardType.Uri,
                    enabled = !busy,
                    supportingText = "A domain, such as example.com",
                )
                TechnicalTextField(
                    value = userName,
                    onValueChange = { userName = it },
                    label = "User name",
                    enabled = !busy,
                )
                ChoiceField(
                    label = "Algorithm",
                    selected = algorithm.label,
                    choices = PasskeyAlgorithm.entries,
                    choiceLabel = PasskeyAlgorithm::label,
                    enabled = !busy,
                    onChoose = { algorithm = it },
                )
                if (error != null) Text(error, color = MaterialTheme.colorScheme.error)
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && chosenVault != null && rpId.isNotBlank() && userName.isNotBlank(),
                onClick = {
                    if (chosenVault != null) {
                        onCreate(PasskeyCreation(chosenVault.reference, rpId, userName, algorithm))
                    }
                },
            ) { Text("Create") }
        },
        dismissButton = { TextButton(onClick = onDismissRequest, enabled = !busy) { Text("Cancel") } },
    )
}

@Composable
private fun ImportDialog(
    vaults: List<VaultChoice>,
    busy: Boolean,
    error: String?,
    onImportFile: (vault: String) -> Unit,
    onImportPasted: (vault: String, json: SecretInput) -> Unit,
    onDismissRequest: () -> Unit,
) {
    var vault by remember { mutableStateOf(vaults.firstOrNull()) }
    val pasted = rememberSecretFieldState()
    val chosenVault = vault
    DernAlertDialog(
        onDismissRequest = {
            pasted.clear()
            onDismissRequest()
        },
        dismissOnClickOutside = false,
        title = { Text("Import passkeys") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ChoiceField(
                    label = "Into vault",
                    selected = chosenVault?.name ?: "Choose a vault",
                    choices = vaults,
                    choiceLabel = VaultChoice::name,
                    enabled = !busy,
                    onChoose = { vault = it },
                )
                Text("Choose a FIDO CXF file, or paste its JSON.")
                OutlinedButton(
                    enabled = !busy && chosenVault != null,
                    onClick = { if (chosenVault != null) onImportFile(chosenVault.reference) },
                ) { Text("Choose file") }
                SecretTextField(
                    state = pasted,
                    label = CXF_PASTE_LABEL,
                    multiline = true,
                    enabled = !busy,
                    isError = error != null,
                    supportingText = error,
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && chosenVault != null && !pasted.isEmpty,
                onClick = {
                    if (chosenVault != null) {
                        val json = pasted.read()
                        pasted.clear()
                        onImportPasted(chosenVault.reference, json)
                    }
                },
            ) { Text("Import") }
        },
        dismissButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    pasted.clear()
                    onDismissRequest()
                },
            ) { Text("Cancel") }
        },
    )
}

/** A labelled button that opens a protected menu of [choices]. */
@Composable
internal fun <T> ChoiceField(
    label: String,
    selected: String,
    choices: List<T>,
    choiceLabel: (T) -> String,
    enabled: Boolean,
    onChoose: (T) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    Column {
        Text(label, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(bottom = 4.dp))
        Box {
            OutlinedButton(
                onClick = { expanded = true },
                enabled = enabled && choices.isNotEmpty(),
                modifier = Modifier.fillMaxWidth(),
            ) { Text(selected) }
            DernDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                for (choice in choices) {
                    DropdownMenuItem(
                        text = { Text(choiceLabel(choice)) },
                        onClick = {
                            expanded = false
                            onChoose(choice)
                        },
                    )
                }
            }
        }
    }
}

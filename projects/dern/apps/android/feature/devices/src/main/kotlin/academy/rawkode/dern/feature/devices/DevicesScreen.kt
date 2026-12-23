package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SponsorSessions
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.qr.QrCode
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory

/** What the Devices & Sync screen needs from the app. */
class DevicesDependencies(
    val backend: DevicesBackend,
    val sponsors: SponsorSessions,
    val clipboard: SensitiveClipboard,
)

/** Test tags of the Devices & Sync screen. */
object DevicesTags {
    const val SCREEN = "devices-screen"
    const val ADD_DEVICE = "devices-add-device"
    const val SPONSOR_PANEL = "devices-sponsor-panel"
    const val PAIRING_QR = "devices-pairing-qr"
    const val PAIRING_CODE = "devices-pairing-code"
    const val TICKET_FIELD = "devices-ticket-field"
    const val MESSAGE = "devices-message"
}

/** The content description of the pairing QR code; it never repeats the ticket. */
const val PAIRING_QR_DESCRIPTION = "Pairing QR code for the new device"

/**
 * Devices & Sync, with its ViewModel in the current store (the unlocked
 * session's route store), so a lock clears it.
 */
@Composable
fun DevicesAndSyncScreen(dependencies: DevicesDependencies, modifier: Modifier = Modifier) {
    val viewModel: DevicesViewModel = viewModel(
        factory = viewModelFactory {
            initializer { DevicesViewModel(dependencies.backend, dependencies.sponsors, dependencies.clipboard) }
        },
    )
    val state by viewModel.state.collectAsStateWithLifecycle()
    DevicesContent(state = state, actions = viewModel.actions(), modifier = modifier)
}

/** Everything the screen can ask its ViewModel to do. */
class DevicesActions(
    val dismissMessage: () -> Unit = {},
    val loadRecovery: () -> Unit = {},
    val testRecoveryPasskey: () -> Unit = {},
    val requestAddRecoveryPasskey: () -> Unit = {},
    val requestReplaceRecoveryPasskey: (String) -> Unit = {},
    val requestRemoveRecoveryPasskey: (String) -> Unit = {},
    val requestReplaceAllRecoveryPasskeys: () -> Unit = {},
    val copyTrustAnchor: () -> Unit = {},
    val requestRevokeDevice: (DeviceSummary) -> Unit = {},
    val openAddDevice: () -> Unit = {},
    val dismissAddDevice: () -> Unit = {},
    val continueAddDevice: (String?) -> Unit = {},
    val cancelReauthentication: () -> Unit = {},
    val startAddDevice: (SecretInput?) -> Unit = {},
    val copyTicket: () -> Unit = {},
    val approveNewDevice: () -> Unit = {},
    val rejectNewDevice: () -> Unit = {},
    val cancelAddDevice: () -> Unit = {},
    val flushOutbox: () -> Unit = {},
    val requestDiscardPendingWrite: (PendingWriteSummary) -> Unit = {},
    val requestPromoteBranch: (ConflictUi, ConflictBranchUi) -> Unit = { _, _ -> },
    val selectVault: (VaultChoice) -> Unit = {},
    val requestRemoveMember: (MemberInfo) -> Unit = {},
    val requestRotateVaultKey: () -> Unit = {},
    val requestSweepVault: () -> Unit = {},
    val confirm: () -> Unit = {},
    val confirmReplaceAll: (Int) -> Unit = {},
    val dismissConfirmation: () -> Unit = {},
)

private fun DevicesViewModel.actions() = DevicesActions(
    dismissMessage = ::dismissMessage,
    loadRecovery = ::loadRecovery,
    testRecoveryPasskey = ::testRecoveryPasskey,
    requestAddRecoveryPasskey = ::requestAddRecoveryPasskey,
    requestReplaceRecoveryPasskey = ::requestReplaceRecoveryPasskey,
    requestRemoveRecoveryPasskey = ::requestRemoveRecoveryPasskey,
    requestReplaceAllRecoveryPasskeys = ::requestReplaceAllRecoveryPasskeys,
    copyTrustAnchor = ::copyTrustAnchor,
    requestRevokeDevice = ::requestRevokeDevice,
    openAddDevice = ::openAddDevice,
    dismissAddDevice = ::dismissAddDevice,
    continueAddDevice = ::continueAddDevice,
    cancelReauthentication = ::cancelReauthentication,
    startAddDevice = ::startAddDevice,
    copyTicket = ::copyTicket,
    approveNewDevice = ::approveNewDevice,
    rejectNewDevice = ::rejectNewDevice,
    cancelAddDevice = ::cancelAddDevice,
    flushOutbox = ::flushOutbox,
    requestDiscardPendingWrite = ::requestDiscardPendingWrite,
    requestPromoteBranch = ::requestPromoteBranch,
    selectVault = ::selectVault,
    requestRemoveMember = ::requestRemoveMember,
    requestRotateVaultKey = ::requestRotateVaultKey,
    requestSweepVault = ::requestSweepVault,
    confirm = ::confirm,
    confirmReplaceAll = ::confirmReplaceAll,
    dismissConfirmation = ::dismissConfirmation,
)

/** The screen for [state]; stateless, so its tests drive it directly. */
@Composable
fun DevicesContent(state: DevicesUiState, actions: DevicesActions, modifier: Modifier = Modifier) {
    LazyColumn(
        modifier = modifier.fillMaxSize().testTag(DevicesTags.SCREEN),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        if (state.busy) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
        state.message?.let { message -> item { MessageCard(message, actions.dismissMessage) } }
        state.sponsor?.let { sponsor -> item { SponsorPanel(sponsor, state.busy, actions) } }
        item { DevicesSection(state, actions) }
        item { RecoverySection(state, actions) }
        item { OutboxSection(state, actions) }
        item { MembersSection(state, actions) }
    }
    if (state.addDeviceDialogOpen) AddDeviceDialog(actions)
    state.reauthentication?.let { prompt ->
        ReauthenticationDialog(
            title = "Add a device",
            message = "Confirm it is you before this phone vouches for a new device and shares every vault key with it.",
            passphraseRequired = prompt.passphraseRequired,
            onConfirm = actions.startAddDevice,
            onDismissRequest = actions.cancelReauthentication,
            errorMessage = prompt.error,
        )
    }
    state.confirmation?.let { ConfirmationDialog(it, state, actions) }
}

/** A titled group of rows, with [footer] for the buttons and words that are not rows. */
@Composable
private fun Section(
    title: String,
    action: (@Composable () -> Unit)? = null,
    footer: (@Composable ColumnScope.() -> Unit)? = null,
    rows: @Composable () -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader(title, action = action)
        DernGroup { rows() }
        footer?.invoke(this)
    }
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
private fun MessageCard(message: String, onDismiss: () -> Unit) {
    Callout(message, Modifier.testTag(DevicesTags.MESSAGE)) {
        TextButton(onClick = onDismiss) { Text("OK") }
    }
}

// ── Recovery passkeys ───────────────────────────────────────────────────────

@Composable
private fun RecoverySection(state: DevicesUiState, actions: DevicesActions) {
    val recovery = state.recovery
    Section(
        title = "Recovery",
        footer = {
            if (recovery != null) {
                Explanation("Any one passkey can recover the account. Test a passkey to identify it in this list.")
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilledTonalButton(
                        onClick = actions.requestAddRecoveryPasskey,
                        enabled = !state.busy && recovery.handles.size < MAXIMUM_RECOVERY_PASSKEYS,
                    ) { Text("Add passkey") }
                    OutlinedButton(onClick = actions.testRecoveryPasskey, enabled = !state.busy) { Text("Test passkey") }
                    TextButton(onClick = actions.loadRecovery, enabled = !state.busy) { Text("Reload") }
                }
            }
        },
    ) {
        val anchor = state.trustAnchor
        DernRow(
            title = "Account fingerprint",
            subtitle = anchor ?: "Not confirmed yet.",
            subtitleMaxLines = 3,
            leading = { RowIcon(DernIcons.Fingerprint) },
            action = if (anchor != null) ({ CopyButton(actions.copyTrustAnchor) }) else null,
        )
        if (recovery == null) {
            DernRow(
                title = "Manage recovery passkeys",
                subtitle = "They open your account when every device is gone",
                enabled = !state.busy,
                onClick = actions.loadRecovery,
                leading = { RowIcon(DernIcons.Key) },
                trailing = { RowChevron() },
            )
        } else {
            for (handle in recovery.handles) {
                RecoveryPasskeyRow(
                    handle = handle,
                    tested = handle == state.testedPasskey,
                    canRemove = recovery.handles.size > 1,
                    enabled = !state.busy,
                    actions = actions,
                )
            }
        }
        DernRow(
            title = "Replace all recovery credentials",
            subtitle = "If a passkey may be in someone else's hands",
            enabled = !state.busy && state.sponsor == null,
            onClick = actions.requestReplaceAllRecoveryPasskeys,
            leading = { RowIcon(DernIcons.Refresh) },
        )
    }
}

/** The first ten characters of a passkey handle, which is how the list names it. */
internal fun shortHandle(handle: String): String = handle.take(10)

@Composable
private fun RecoveryPasskeyRow(
    handle: String,
    tested: Boolean,
    canRemove: Boolean,
    enabled: Boolean,
    actions: DevicesActions,
) {
    var menuOpen by remember { mutableStateOf(false) }
    DernRow(
        title = "Passkey ${shortHandle(handle)}",
        subtitle = if (tested) "Verified just now" else null,
        leading = { RowIcon(DernIcons.Key) },
        action = {
            Box {
                IconButton(onClick = { menuOpen = true }, enabled = enabled) {
                    Icon(DernIcons.MoreVert, contentDescription = "Manage passkey ${shortHandle(handle)}")
                }
                DernDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                    DropdownMenuItem(
                        text = { Text("Replace") },
                        onClick = {
                            menuOpen = false
                            actions.requestReplaceRecoveryPasskey(handle)
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("Remove") },
                        enabled = canRemove,
                        onClick = {
                            menuOpen = false
                            actions.requestRemoveRecoveryPasskey(handle)
                        },
                    )
                }
            }
        },
    )
}

// ── Devices ─────────────────────────────────────────────────────────────────

@Composable
private fun DevicesSection(state: DevicesUiState, actions: DevicesActions) {
    Section(
        title = "Your devices (${state.devices.size})",
        footer = {
            FilledTonalButton(
                onClick = actions.openAddDevice,
                enabled = !state.busy && state.sponsor == null,
                modifier = Modifier.testTag(DevicesTags.ADD_DEVICE),
            ) {
                Icon(DernIcons.Add, contentDescription = null, modifier = Modifier.padding(end = 8.dp).size(18.dp))
                Text("Add device")
            }
        },
    ) {
        if (state.devices.isEmpty()) DernRow(title = "No device certificates found.")
        for (device in state.devices) DeviceRow(device, state.busy, actions)
    }
}

@Composable
private fun DeviceRow(device: DeviceSummary, busy: Boolean, actions: DevicesActions) {
    DernRow(
        title = device.name,
        subtitle = listOfNotNull(
            "This device".takeIf { device.thisDevice },
            // A full device is the usual kind, and says nothing.
            device.kind.replaceFirstChar { it.uppercase() }.takeIf { device.kind != FULL_DEVICE },
            device.issuerName?.let { "Added by $it" } ?: "Your first device",
        ).joinToString(" · "),
        leading = { RowIcon(if (device.thisDevice) DernIcons.PhoneLock else DernIcons.Devices) },
        action = {
            when {
                device.revoked -> Text(
                    "Revoked",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(end = 12.dp),
                )
                device.thisDevice -> Unit
                else -> TextButton(onClick = { actions.requestRevokeDevice(device) }, enabled = !busy) {
                    Text("Revoke", color = MaterialTheme.colorScheme.error)
                }
            }
        },
    )
}

private const val FULL_DEVICE = "full"

// ── Adding a device ─────────────────────────────────────────────────────────

@Composable
private fun AddDeviceDialog(actions: DevicesActions) {
    // In memory only: never saved to instance state.
    var ticket by remember { mutableStateOf("") }
    DernAlertDialog(
        onDismissRequest = {
            ticket = ""
            actions.dismissAddDevice()
        },
        title = { Text("Add device") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("Show a QR code for the new device to scan, or paste the dernpair: ticket the new device shows.")
                TechnicalTextField(
                    value = ticket,
                    onValueChange = { ticket = it },
                    label = "Pairing ticket (optional)",
                    noLearning = true,
                    modifier = Modifier.fillMaxWidth().testTag(DevicesTags.TICKET_FIELD),
                )
            }
        },
        confirmButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(
                    onClick = {
                        ticket = ""
                        actions.continueAddDevice(null)
                    },
                ) { Text("Show QR code") }
                TextButton(
                    enabled = ticket.isNotBlank(),
                    onClick = {
                        val pasted = ticket
                        ticket = ""
                        actions.continueAddDevice(pasted)
                    },
                ) { Text("Pair with ticket") }
            }
        },
        dismissButton = {
            TextButton(
                onClick = {
                    ticket = ""
                    actions.dismissAddDevice()
                },
            ) { Text("Cancel") }
        },
    )
}

@Composable
private fun SponsorPanel(sponsor: SponsorUi, busy: Boolean, actions: DevicesActions) {
    Card(
        modifier = Modifier.fillMaxWidth().testTag(DevicesTags.SPONSOR_PANEL),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Add a device", style = MaterialTheme.typography.titleMedium)
            val ticket = sponsor.ticket
            if (ticket != null && sponsor.phase == SponsorPhase.WaitingForPeer) {
                val qr = sponsor.qr
                if (qr != null) {
                    QrCode(
                        matrix = qr,
                        contentDescription = PAIRING_QR_DESCRIPTION,
                        modifier = Modifier
                            .align(Alignment.CenterHorizontally)
                            .widthIn(max = 280.dp)
                            .fillMaxWidth()
                            .testTag(DevicesTags.PAIRING_QR),
                    )
                } else {
                    Text("Use the ticket below on the new device.", style = MaterialTheme.typography.bodySmall)
                }
                Text("Pairing ticket", style = MaterialTheme.typography.labelMedium)
                SecretValueText(value = ticket, revealKey = ticket, onCopy = actions.copyTicket)
            }
            when (sponsor.phase) {
                SponsorPhase.Starting, SponsorPhase.WaitingForPeer -> {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                        Text(
                            if (sponsor.phase == SponsorPhase.Starting) {
                                "Starting…"
                            } else {
                                "Waiting for the new device to connect…"
                            },
                        )
                    }
                    OutlinedButton(onClick = actions.cancelAddDevice) { Text("Cancel") }
                }
                SponsorPhase.AwaitingApproval, SponsorPhase.Approving -> {
                    Text(
                        "Device: ${sponsor.peerName.orEmpty()} (${sponsor.peerKind ?: "full"})",
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text("Pairing code", style = MaterialTheme.typography.labelMedium)
                    Text(
                        sponsor.code.orEmpty(),
                        style = MaterialTheme.typography.headlineMedium,
                        fontFamily = FontFamily.Monospace,
                        modifier = Modifier.testTag(DevicesTags.PAIRING_CODE),
                    )
                    Text("Approve only if the new device shows exactly this code.")
                    val approving = sponsor.phase == SponsorPhase.Approving
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilledTonalButton(onClick = actions.approveNewDevice, enabled = !approving && !busy) {
                            Text("Codes match, approve")
                        }
                        OutlinedButton(onClick = actions.rejectNewDevice, enabled = !approving) { Text("Reject") }
                    }
                }
            }
        }
    }
}

// ── Outbox and conflicts ────────────────────────────────────────────────────

@Composable
private fun OutboxSection(state: DevicesUiState, actions: DevicesActions) {
    Section(
        title = "Sync",
        action = { TextButton(onClick = actions.flushOutbox, enabled = !state.busy) { Text("Sync now") } },
    ) {
        if (state.pendingWrites.isEmpty() && state.conflicts.isEmpty()) {
            DernRow(title = "All vault edits are synchronised.", leading = { RowIcon(DernIcons.Check) })
        }
        for (write in state.pendingWrites) {
            DernRow(
                title = write.itemName,
                subtitle = listOf(
                    writeLabel(write.opKind),
                    write.vaultName,
                    write.conflict?.let { "Conflict: $it" } ?: "Waiting to sync",
                ).joinToString(" · "),
                leading = { RowIcon(if (write.conflict != null) DernIcons.Error else DernIcons.Upload) },
                action = {
                    IconButton(onClick = { actions.requestDiscardPendingWrite(write) }, enabled = !state.busy) {
                        Icon(DernIcons.Delete, contentDescription = "Discard the changes to ${write.itemName}")
                    }
                },
            )
        }
        for (conflict in state.conflicts) {
            DernRow(
                title = "Conflicting edits: ${conflict.itemName}",
                subtitle = "Choose the version to keep",
                leading = { RowIcon(DernIcons.Split) },
                below = {
                    for (branch in conflict.branches) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                "Version ${branch.version} by ${branch.authorDevice}${if (branch.isWinner) " (current)" else ""}",
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            TextButton(
                                onClick = { actions.requestPromoteBranch(conflict, branch) },
                                enabled = !state.busy,
                            ) { Text("Keep this") }
                        }
                    }
                },
            )
        }
    }
}

/** What a waiting write does, in words. Rust calls an edit a save or an upsert. */
private fun writeLabel(opKind: String): String = when (opKind) {
    "save", "upsert" -> "Edited"
    "trash" -> "Moved to Trash"
    "delete" -> "Deleted"
    else -> opKind.replaceFirstChar { it.uppercase() }
}

// ── Members ─────────────────────────────────────────────────────────────────

@Composable
private fun MembersSection(state: DevicesUiState, actions: DevicesActions) {
    val vault = state.selectedVault ?: return
    Section(
        title = "Members",
        action = { VaultPicker(state, actions) },
        footer = {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = actions.requestSweepVault, enabled = !state.busy) { Text("Remove expired") }
                OutlinedButton(onClick = actions.requestRotateVaultKey, enabled = !state.busy) { Text("Rotate key") }
            }
        },
    ) {
        if (state.members.isEmpty()) {
            DernRow(title = "Only you in ${vault.name}.", leading = { RowIcon(DernIcons.Person) })
        }
        for (member in state.members) {
            DernRow(
                title = if (member.me) "You" else member.did,
                subtitle = listOfNotNull(
                    member.role.replaceFirstChar { it.uppercase() },
                    if (member.confirmed) "confirmed" else "unconfirmed",
                    "expired".takeIf { member.expired },
                ).joinToString(" · "),
                leading = { RowIcon(DernIcons.Person) },
                action = if (member.me) {
                    null
                } else {
                    {
                        TextButton(onClick = { actions.requestRemoveMember(member) }, enabled = !state.busy) {
                            Text("Remove", color = MaterialTheme.colorScheme.error)
                        }
                    }
                },
            )
        }
    }
}

@Composable
private fun VaultPicker(state: DevicesUiState, actions: DevicesActions) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, enabled = !state.busy) {
            Text(state.selectedVault?.name.orEmpty())
            Icon(DernIcons.ExpandMore, contentDescription = "Choose a vault")
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for (vault in state.vaults) {
                DropdownMenuItem(
                    text = { Text(vault.name) },
                    onClick = {
                        open = false
                        actions.selectVault(vault)
                    },
                )
            }
        }
    }
}

// ── Confirmations ───────────────────────────────────────────────────────────

@Composable
private fun ConfirmationDialog(confirmation: Confirmation, state: DevicesUiState, actions: DevicesActions) {
    when (confirmation) {
        Confirmation.AddRecoveryPasskey -> ConfirmDialog(
            title = "Add a recovery passkey?",
            message = "Verify one current passkey. Then save and verify a new one with an independent provider " +
                "or security key. Either can recover your account.",
            confirmLabel = "Add",
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.ReplaceRecoveryPasskey -> ConfirmDialog(
            title = "Replace passkey ${shortHandle(confirmation.handle)}?",
            message = rotationPrompt(state, remove = false),
            confirmLabel = "Replace",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.RemoveRecoveryPasskey -> ConfirmDialog(
            title = "Remove passkey ${shortHandle(confirmation.handle)}?",
            message = rotationPrompt(state, remove = true),
            confirmLabel = "Remove",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        Confirmation.ReplaceAllRecoveryPasskeys -> DernAlertDialog(
            onDismissRequest = actions.dismissConfirmation,
            title = { Text("Replace all recovery credentials?") },
            text = {
                Text(
                    "Verify a current passkey and enrol new ones. Choose two separate providers if possible. " +
                        "This rotates account and owned vault keys. Old credentials may still open past backups. " +
                        "Revoke lost devices separately.",
                )
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { actions.confirmReplaceAll(1) }) { Text("Enrol one") }
                    TextButton(onClick = { actions.confirmReplaceAll(2) }) { Text("Enrol two") }
                }
            },
            dismissButton = { TextButton(onClick = actions.dismissConfirmation) { Text("Cancel") } },
        )
        is Confirmation.RevokeDevice -> RevokeDialog(confirmation, actions)
        is Confirmation.DiscardPendingWrite -> ConfirmDialog(
            title = "Discard local changes?",
            message = "Unsynced changes to \"${confirmation.write.itemName}\" will be lost.",
            confirmLabel = "Discard",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.PromoteBranch -> ConfirmDialog(
            title = "Keep version ${confirmation.branch.version}?",
            message = "\"${confirmation.conflict.itemName}\" keeps the version by ${confirmation.branch.authorDevice}. " +
                "The other conflicting versions are dropped.",
            confirmLabel = "Keep this version",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.RemoveMember -> ConfirmDialog(
            title = "Remove this member?",
            message = "${confirmation.member.did} loses access to ${confirmation.vault.name}, and the vault key " +
                "is rotated.",
            confirmLabel = "Remove",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.RotateVaultKey -> ConfirmDialog(
            title = "Rotate the key of ${confirmation.vault.name}?",
            message = "Every member gets the new key. Copies taken before keep opening with the old one.",
            confirmLabel = "Rotate",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
        is Confirmation.SweepVault -> ConfirmDialog(
            title = "Remove expired members?",
            message = "Members of ${confirmation.vault.name} whose access expired are removed.",
            confirmLabel = "Remove expired",
            destructive = true,
            onConfirm = actions.confirm,
            onDismissRequest = actions.dismissConfirmation,
        )
    }
}

private fun rotationPrompt(state: DevicesUiState, remove: Boolean): String = buildList {
    add(
        if (state.recovery?.handles?.size == 1) {
            "Verify your current passkey."
        } else {
            "Verify each passkey you are keeping once, in any order. Do not choose the one you are retiring."
        },
    )
    if (!remove) add("Then save and verify one new passkey.")
    add(
        "This rotates your account and vault keys. Save the new fingerprint afterwards. Old copies may still " +
            "open with the retired passkey. Revoke lost devices separately.",
    )
}.joinToString(" ")

@Composable
private fun RevokeDialog(confirmation: Confirmation.RevokeDevice, actions: DevicesActions) {
    val device = confirmation.device
    val preview = confirmation.preview
    DernAlertDialog(
        onDismissRequest = actions.dismissConfirmation,
        title = { Text("Revoke ${device.name}?") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (preview.wouldRevokeThisDevice) {
                    Text(
                        "${device.name} vouched for this device, so revoking it would revoke this device too. " +
                            "Revoke it from another root-certified device.",
                        color = MaterialTheme.colorScheme.error,
                    )
                } else {
                    if (preview.cascadeRevoked.isNotEmpty()) {
                        Text("Also revokes ${preview.cascadeRevoked.size} device(s) it vouched for:", fontWeight = FontWeight.SemiBold)
                        for (dependent in preview.cascadeRevoked) Text("${dependent.name} (${dependent.kind})")
                        HorizontalDivider()
                    }
                    Text("Verify an account passkey to revoke this device.")
                }
            }
        },
        confirmButton = {
            if (!preview.wouldRevokeThisDevice) {
                TextButton(onClick = actions.confirm) {
                    Text("Revoke device", color = MaterialTheme.colorScheme.error)
                }
            }
        },
        dismissButton = { TextButton(onClick = actions.dismissConfirmation) { Text("Cancel") } },
    )
}

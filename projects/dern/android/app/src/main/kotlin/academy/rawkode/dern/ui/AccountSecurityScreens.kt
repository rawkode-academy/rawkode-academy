package academy.rawkode.dern.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.Init2skdResult
import academy.rawkode.dern.core.RevokePreview

/** 2SKD brand-new Dern account creation screen. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CreateAccountScreen(vm: DernViewModel) {
    var handle by rememberSaveable { mutableStateOf("") }
    var deviceName by rememberSaveable { mutableStateOf(vm.defaultDeviceName) }
    var masterPassword by remember { mutableStateOf("") }
    var confirmMaster by remember { mutableStateOf("") }
    var localPassphrase by remember { mutableStateOf("") }
    var confirmLocal by remember { mutableStateOf("") }
    val keystoreAvailable = remember { vm.keystoreAvailable }
    val strongBiometricAvailable = remember { vm.strongBiometricAvailable }
    var useKeystore by rememberSaveable { mutableStateOf(keystoreAvailable) }
    var invalidateOnNewBiometric by rememberSaveable { mutableStateOf(false) }

    val effectiveKeystore = keystoreAvailable && useKeystore
    val masterMismatch = confirmMaster.isNotEmpty() && confirmMaster != masterPassword
    val localMismatch = confirmLocal.isNotEmpty() && confirmLocal != localPassphrase
    val ready = handle.isNotBlank() &&
        deviceName.isNotBlank() &&
        masterPassword.length >= 8 &&
        masterPassword == confirmMaster &&
        (effectiveKeystore || (localPassphrase.length >= 8 && localPassphrase == confirmLocal))

    Form {
        Text("Create a new Dern account", style = MaterialTheme.typography.headlineSmall)
        Text(
            "Dern derives your account key locally from your Master Password and a generated Secret Key (2SKD). " +
                "Neither ever leaves this device.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedTextField(
            value = handle,
            onValueChange = { handle = it },
            label = { Text("Handle or DID") },
            placeholder = { Text("you.bsky.social") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = deviceName,
            onValueChange = { deviceName = it },
            label = { Text("Name of this device") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        SecretField(masterPassword, { masterPassword = it }, "Master Password (min 8 chars)")
        SecretField(confirmMaster, { confirmMaster = it }, "Master Password again", isError = masterMismatch)

        if (keystoreAvailable) {
            Text("How to unlock this phone", style = MaterialTheme.typography.labelLarge)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(selected = useKeystore, onClick = { useKeystore = true }, label = { Text("Fingerprint or screen lock") })
                FilterChip(selected = !useKeystore, onClick = { useKeystore = false }, label = { Text("Passphrase") })
            }
        }
        if (effectiveKeystore && strongBiometricAvailable) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                Column(Modifier.weight(1f)) {
                    Text("Require re-pairing if biometrics change", style = MaterialTheme.typography.bodyMedium)
                    Text(
                        "Invalidates this device's key if a new fingerprint or face is enrolled.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Switch(checked = invalidateOnNewBiometric, onCheckedChange = { invalidateOnNewBiometric = it })
            }
        } else if (!effectiveKeystore) {
            SecretField(localPassphrase, { localPassphrase = it }, "Local phone unlock passphrase")
            SecretField(confirmLocal, { confirmLocal = it }, "Passphrase again", isError = localMismatch)
        }

        Button(
            enabled = ready && !vm.busy,
            onClick = {
                val localSecret = if (effectiveKeystore) null else localPassphrase
                vm.createAccount2skd(handle, masterPassword, deviceName, localSecret, invalidateOnNewBiometric)
            },
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Sign in & create account") }
    }
}

/** Mandatory Secret Key & Emergency Kit PDF backup screen shown after 2SKD initialization. */
@Composable
internal fun EmergencyKitScreen(vm: DernViewModel, result: Init2skdResult) {
    val context = LocalContext.current
    var acknowledged by remember { mutableStateOf(false) }
    var pdfSaved by remember { mutableStateOf(false) }
    val savePdfLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/pdf"),
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.openOutputStream(uri)?.use { it.write(result.emergencyKitPdf) }
                pdfSaved = true
            }
        }
    }

    Form {
        Text("Save your Emergency Kit", style = MaterialTheme.typography.headlineSmall)
        Surface(
            shape = MaterialTheme.shapes.medium,
            color = MaterialTheme.colorScheme.errorContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.padding(14.dp), verticalAlignment = Alignment.Top) {
                Icon(Icons.Filled.Warning, contentDescription = null, tint = MaterialTheme.colorScheme.onErrorContainer)
                Spacer(Modifier.width(10.dp))
                Text(
                    "Save this Secret Key and Emergency Kit PDF offline now. If you lose both your devices and this Secret Key, your vaults cannot be recovered.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                )
            }
        }
        Surface(
            shape = MaterialTheme.shapes.medium,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Secret Key", style = MaterialTheme.typography.labelLarge)
                SelectionContainer {
                    Text(result.secretKey, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.SemiBold)
                }
                OutlinedButton(onClick = { copy(context, "Dern Secret Key", result.secretKey, sensitive = true) }) {
                    Icon(Icons.Filled.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Copy Secret Key")
                }
            }
        }
        QrCode(result.secretKey)
        Button(
            onClick = { savePdfLauncher.launch("dern-emergency-kit.pdf") },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Icon(Icons.Filled.Download, contentDescription = null)
            Spacer(Modifier.width(8.dp))
            Text(if (pdfSaved) "Emergency Kit PDF saved ✓" else "Save Emergency Kit PDF")
        }
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Checkbox(checked = acknowledged, onCheckedChange = { acknowledged = it })
            Spacer(Modifier.width(8.dp))
            Text("I have saved my Secret Key and Master Password safely.")
        }
        Button(
            enabled = acknowledged,
            onClick = vm::finishEmergencyKit,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Continue to Vaults") }
    }
}

/** Dialog prompting for Secret Key to export Emergency Kit PDF from Account settings. */
@Composable
internal fun ExportEmergencyKitDialog(vm: DernViewModel, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var secretKey by remember { mutableStateOf("") }
    var pendingPdf by remember { mutableStateOf<ByteArray?>(null) }
    val scanKey = rememberSecretKeyScanner { secretKey = it }
    val savePdf = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/pdf"),
    ) { uri ->
        val bytes = pendingPdf
        if (uri != null && bytes != null) {
            runCatching {
                context.contentResolver.openOutputStream(uri)?.use { it.write(bytes) }
                pendingPdf = null
                onDismiss()
            }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Export Emergency Kit PDF") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Enter or scan your DERN-A1-... Secret Key to generate a printable Emergency Kit PDF.")
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = secretKey,
                        onValueChange = { secretKey = it },
                        label = { Text("Secret Key") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = scanKey) {
                        Icon(Icons.Filled.QrCodeScanner, contentDescription = "Scan Secret Key QR")
                    }
                }
                if (pendingPdf != null) {
                    Button(
                        onClick = { savePdf.launch("dern-emergency-kit.pdf") },
                        modifier = Modifier.fillMaxWidth(),
                    ) { Text("Choose PDF destination") }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = secretKey.isNotBlank() && !vm.busy,
                onClick = {
                    vm.exportEmergencyKitPdf(secretKey.trim()) { bytes ->
                        pendingPdf = bytes
                        savePdf.launch("dern-emergency-kit.pdf")
                    }
                },
            ) { Text("Generate PDF") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Device revocation confirmation dialog showing full vouch cascade impact. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RevokeDeviceDialog(
    vm: DernViewModel,
    device: DeviceSummary,
    preview: RevokePreview?,
    onDismiss: () -> Unit,
) {
    var use2skd by remember { mutableStateOf(true) }
    var masterPassword by remember { mutableStateOf("") }
    var secretKey by remember { mutableStateOf("") }
    var legacyKit by remember { mutableStateOf("") }
    val scanKey = rememberSecretKeyScanner { secretKey = it }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Revoke ${device.name}?") },
        text = {
            Column(
                Modifier
                    .heightIn(max = 420.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (preview == null) {
                    Text("Calculating vouch cascade impact…")
                } else {
                    if (preview.wouldRevokeThisDevice) {
                        Surface(
                            shape = MaterialTheme.shapes.medium,
                            color = MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                "Blocked: \"${device.name}\" vouched for this phone. Revoking it would also revoke this phone itself. " +
                                    "Revoke from another root-certified device or recover with your Emergency Kit.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.padding(10.dp),
                            )
                        }
                    } else {
                        if (preview.cascadeRevoked.isNotEmpty()) {
                            Surface(
                                shape = MaterialTheme.shapes.medium,
                                color = MaterialTheme.colorScheme.errorContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        "Vouch cascade warning: revoking \"${device.name}\" also permanently revokes ${preview.cascadeRevoked.size} dependent device(s):",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = MaterialTheme.colorScheme.onErrorContainer,
                                    )
                                    preview.cascadeRevoked.forEach { dep ->
                                        Text(
                                            "• ${dep.name} (${dep.kind})",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onErrorContainer,
                                        )
                                    }
                                }
                            }
                        }
                        Text(
                            "Revoking publishes a signed revocation, rotates every owned vault's key, and flags affected secrets for rotation.",
                            style = MaterialTheme.typography.bodySmall,
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            FilterChip(selected = use2skd, onClick = { use2skd = true }, label = { Text("Master Password + Secret Key") })
                            FilterChip(selected = !use2skd, onClick = { use2skd = false }, label = { Text("Legacy Recovery Kit") })
                        }
                        if (use2skd) {
                            SecretField(masterPassword, { masterPassword = it }, "Master Password")
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                OutlinedTextField(
                                    value = secretKey,
                                    onValueChange = { secretKey = it },
                                    label = { Text("Secret Key (DERN-A1-...)") },
                                    singleLine = true,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(onClick = scanKey) {
                                    Icon(Icons.Filled.QrCodeScanner, contentDescription = "Scan Secret Key QR")
                                }
                            }
                        } else {
                            SecretField(legacyKit, { legacyKit = it }, "Legacy Recovery Kit")
                        }
                    }
                }
            }
        },
        confirmButton = {
            val canConfirm = preview != null && !preview.wouldRevokeThisDevice && !vm.busy &&
                if (use2skd) masterPassword.isNotEmpty() && secretKey.isNotBlank() else legacyKit.isNotBlank()
            TextButton(
                enabled = canConfirm,
                colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                onClick = {
                    if (use2skd) {
                        vm.revokeDeviceWith2skd(device.id, masterPassword, secretKey.trim())
                    } else {
                        vm.revokeDeviceWithKit(device.id, legacyKit.trim())
                    }
                },
            ) { Text("Revoke device") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

package academy.rawkode.dern.ui

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.GroupAdd
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.Screen
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.VaultSummary

@Composable
fun DernApp(vm: DernViewModel) {
    DernTheme {
        BackHandler(enabled = vm.screen.canGoBack()) { vm.back() }
        val screen = vm.screen
        var newVault by remember { mutableStateOf(false) }
        Scaffold(
            topBar = { TopBar(vm, screen) },
            floatingActionButton = {
                if (screen is Screen.Items) {
                    FloatingActionButton(onClick = { vm.newItem(screen.vault) }) {
                        Icon(Icons.Filled.Add, contentDescription = "New item")
                    }
                } else if (screen == Screen.Vaults) {
                    FloatingActionButton(onClick = { newVault = true }) {
                        Icon(Icons.Filled.Add, contentDescription = "New vault")
                    }
                }
            },
            modifier = Modifier.fillMaxSize(),
        ) { padding ->
            Column(
                Modifier
                    .padding(padding)
                    .fillMaxSize()
                    .imePadding(),
            ) {
                if (vm.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                when (screen) {
                    Screen.Loading -> Centered { CircularProgressIndicator() }
                    Screen.Welcome -> Welcome(vm)
                    is Screen.SetupForm -> SetupForm(vm, screen.recover)
                    Screen.SettingUp -> SettingUp(vm)
                    Screen.Locked -> Locked(vm)
                    Screen.Vaults -> Vaults(vm)
                    is Screen.Items -> Items(vm, screen.vault)
                    is Screen.Item -> ItemScreen(vm.item)
                    is Screen.EditItem -> ItemEditor(vm, screen.vault, screen.name)
                    is Screen.Members -> MembersScreen(vm, screen.vault)
                    Screen.Account -> Account(vm)
                    Screen.AddDevice -> AddDevice(vm)
                }
            }
        }
        vm.error?.let { message ->
            AlertDialog(
                onDismissRequest = vm::dismissError,
                confirmButton = { TextButton(onClick = vm::dismissError) { Text("OK") } },
                title = { Text("Something went wrong") },
                text = { Text(message) },
            )
        }
        SharingDialogs(vm)
        if (newVault) {
            NewVaultDialog(onDismiss = { newVault = false }) { name, personal ->
                newVault = false
                vm.sharing.createVault(name, personal)
            }
        }
    }
}

private fun Screen.canGoBack() = when (this) {
    is Screen.Item, is Screen.EditItem, is Screen.Items, is Screen.Members, Screen.Account,
    Screen.AddDevice, is Screen.SetupForm, Screen.SettingUp -> true
    else -> false
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TopBar(vm: DernViewModel, screen: Screen) {
    var joining by remember { mutableStateOf(false) }
    if (joining) {
        JoinVaultDialog(onDismiss = { joining = false }) { reference ->
            joining = false
            vm.sharing.joinVault(reference)
        }
    }
    val title = when (screen) {
        is Screen.Items -> screen.vault.name
        is Screen.Item -> screen.name
        is Screen.EditItem -> screen.name ?: "New item"
        is Screen.Members -> "${screen.vault.name} · members"
        Screen.Account -> "Account"
        Screen.AddDevice -> "Add a device"
        is Screen.SetupForm -> if (screen.recover) "Recover" else "Pair"
        Screen.SettingUp -> "Setting up"
        else -> "Dern"
    }
    TopAppBar(
        title = { Text(title, maxLines = 1) },
        navigationIcon = {
            if (screen.canGoBack()) {
                IconButton(onClick = { vm.back() }) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back")
                }
            }
        },
        actions = {
            when (screen) {
                Screen.Vaults -> {
                    IconButton(onClick = { joining = true }) {
                        Icon(Icons.Filled.GroupAdd, contentDescription = "Join a vault")
                    }
                    IconButton(onClick = vm::refreshVaults) {
                        Icon(Icons.Filled.Refresh, contentDescription = "Refresh")
                    }
                    IconButton(onClick = vm::openAccount) {
                        Icon(Icons.Filled.AccountCircle, contentDescription = "Account")
                    }
                    IconButton(onClick = vm::lock) {
                        Icon(Icons.Filled.Lock, contentDescription = "Lock")
                    }
                }
                is Screen.Items -> {
                    IconButton(onClick = { vm.openMembers(screen.vault) }) {
                        Icon(Icons.Filled.Group, contentDescription = "Members")
                    }
                    IconButton(onClick = { vm.openVault(screen.vault) }) {
                        Icon(Icons.Filled.Refresh, contentDescription = "Refresh")
                    }
                }
                is Screen.Members -> IconButton(onClick = { vm.openMembers(screen.vault) }) {
                    Icon(Icons.Filled.Refresh, contentDescription = "Refresh")
                }
                is Screen.Item -> ItemActions(vm, screen)
                else -> {}
            }
        },
    )
}

@Composable
private fun ItemActions(vm: DernViewModel, screen: Screen.Item) {
    var confirming by remember(screen) { mutableStateOf(false) }
    var sharing by remember(screen) { mutableStateOf(false) }
    val item = vm.item ?: return
    if (screen.vault.role == "owner") {
        IconButton(onClick = { sharing = true }) {
            Icon(Icons.Filled.PersonAdd, contentDescription = "Share")
        }
    }
    if (sharing) {
        ShareDialog(
            title = "Share ${screen.name}",
            roles = listOf("reader", "writer"),
            onDismiss = { sharing = false },
        ) { account, role, expiresIn ->
            sharing = false
            vm.sharing.shareItem(screen.vault, screen.name, account, role, expiresIn)
        }
    }
    IconButton(onClick = { vm.editItem(screen.vault, screen.name) }) {
        Icon(Icons.Filled.Edit, contentDescription = "Edit")
    }
    IconButton(onClick = { confirming = true }) {
        Icon(Icons.Filled.Delete, contentDescription = "Delete")
    }
    if (confirming) {
        ConfirmDelete(
            item,
            shared = item.vault != screen.vault.reference,
            onConfirm = {
                confirming = false
                vm.deleteItem(screen.vault, screen.name)
            },
            onDismiss = { confirming = false },
        )
    }
}

@Composable
internal fun Centered(content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) { content() }
}

@Composable
internal fun Form(content: @Composable () -> Unit) {
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) { content() }
}

@Composable
private fun Welcome(vm: DernViewModel) {
    Form {
        Text("Dern", style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.Bold)
        Text(
            "Post-quantum, end-to-end encrypted secrets on your atproto account. " +
                "This phone joins an account that already uses Dern.",
            style = MaterialTheme.typography.bodyLarge,
        )
        Spacer(Modifier.height(8.dp))
        Button(onClick = { vm.startSetup(recover = false) }, modifier = Modifier.fillMaxWidth()) {
            Text("Pair with another device")
        }
        Text(
            "Sign in, then scan the code a device that is already set up shows " +
                "(`dern device add` on a computer), or show one for it to scan.",
            style = MaterialTheme.typography.bodySmall,
        )
        OutlinedButton(onClick = { vm.startSetup(recover = true) }, modifier = Modifier.fillMaxWidth()) {
            Text("Use the recovery kit")
        }
        Text(
            "Type the recovery kit in instead, when no other device is to hand.",
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun SetupForm(vm: DernViewModel, recover: Boolean) {
    var handle by rememberSaveable { mutableStateOf("") }
    var deviceName by rememberSaveable { mutableStateOf(vm.defaultDeviceName) }
    var kit by remember { mutableStateOf("") }
    var passphrase by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var ticket by remember { mutableStateOf<String?>(null) }
    val scan = rememberTicketScanner { ticket = it }
    // With a fingerprint or screen lock, the Keystore seals the keys and no
    // passphrase is needed.
    val keystore = remember { vm.keystoreAvailable }
    val mismatch = confirm.isNotEmpty() && confirm != passphrase
    val ready = handle.isNotBlank() && deviceName.isNotBlank() &&
        (keystore || (passphrase.length >= 8 && passphrase == confirm)) &&
        (!recover || kit.isNotBlank())
    Form {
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
        if (recover) {
            SecretField(kit, { kit = it }, "Recovery kit")
        } else if (ticket == null) {
            OutlinedButton(onClick = scan, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Filled.QrCodeScanner, contentDescription = null)
                Spacer(Modifier.size(8.dp))
                Text("Scan the other device's code")
            }
            Text(
                "Optional: run `dern device add` on a computer that is set up and scan its code. " +
                    "Without one, this phone shows a code for the other device to scan.",
                style = MaterialTheme.typography.bodySmall,
            )
        } else {
            Text("Code scanned. Sign in to pair.", style = MaterialTheme.typography.bodyMedium)
        }
        if (keystore) {
            Text(
                "You'll unlock Dern with your fingerprint or screen lock. A key in this " +
                    "phone's secure hardware seals Dern's keys and never leaves it.",
                style = MaterialTheme.typography.bodySmall,
            )
        } else {
            SecretField(passphrase, { passphrase = it }, "New passphrase for this phone")
            SecretField(confirm, { confirm = it }, "Passphrase again", isError = mismatch)
            Text(
                "The passphrase seals this phone's keys. It never leaves the phone, " +
                    "and at least eight characters are needed. Set a screen lock to use " +
                    "your fingerprint instead.",
                style = MaterialTheme.typography.bodySmall,
            )
        }
        Button(
            enabled = ready,
            onClick = {
                val secret = if (keystore) null else passphrase
                if (recover) {
                    vm.recover(handle, kit, deviceName, secret)
                } else {
                    vm.pair(handle, deviceName, secret, ticket)
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Sign in") }
    }
}

@Composable
private fun SecretField(
    value: String,
    onChange: (String) -> Unit,
    label: String,
    isError: Boolean = false,
    onDone: (() -> Unit)? = null,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        label = { Text(label) },
        singleLine = true,
        isError = isError,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(
            keyboardType = KeyboardType.Password,
            autoCorrectEnabled = false,
            imeAction = if (onDone != null) ImeAction.Done else ImeAction.Next,
        ),
        keyboardActions = androidx.compose.foundation.text.KeyboardActions(onDone = { onDone?.invoke() }),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun SettingUp(vm: DernViewModel) {
    val p = vm.progress
    val context = LocalContext.current
    LaunchedEffect(p.signInUrl) {
        p.signInUrl?.let { openLink(context, it) }
    }
    Form {
        Text(p.message, style = MaterialTheme.typography.titleMedium)
        if (p.ticket == null) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        p.signInUrl?.takeIf { p.ticket == null }?.let { url ->
            OutlinedButton(onClick = { openLink(context, url) }, modifier = Modifier.fillMaxWidth()) {
                Text("Open the sign-in page again")
            }
            Text(
                "After you approve, come back to Dern.",
                style = MaterialTheme.typography.bodySmall,
            )
        }
        p.ticket?.let { ticket ->
            if (p.pairingCode == null) {
                TicketPanel(ticket, "dern device add -")
                Text(
                    "The ticket lets one device enrol this phone, once. Waiting for it…",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
        p.pairingCode?.let { code ->
            Text("Pairing code", style = MaterialTheme.typography.labelLarge)
            Text(
                code,
                style = MaterialTheme.typography.displaySmall,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
            )
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        TextButton(onClick = vm::cancelSetup) { Text("Cancel") }
    }
}

@Composable
private fun Locked(vm: DernViewModel) {
    if (vm.unlockMethod == UnlockMethod.DEVICE_KEY) {
        // Ask straight away; the button is for after a cancelled prompt.
        LaunchedEffect(Unit) { vm.unlockWithKeys() }
        Form {
            Spacer(Modifier.height(48.dp))
            Icon(Icons.Filled.Lock, contentDescription = null, modifier = Modifier.size(48.dp))
            Text("Dern is locked", style = MaterialTheme.typography.headlineSmall)
            Button(
                enabled = !vm.busy,
                onClick = vm::unlockWithKeys,
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Unlock") }
        }
        return
    }
    var passphrase by remember { mutableStateOf("") }
    val submit = { if (passphrase.isNotEmpty()) vm.unlock(passphrase) }
    Form {
        Spacer(Modifier.height(48.dp))
        Icon(Icons.Filled.Lock, contentDescription = null, modifier = Modifier.size(48.dp))
        Text("Dern is locked", style = MaterialTheme.typography.headlineSmall)
        SecretField(passphrase, { passphrase = it }, "Passphrase", onDone = submit)
        Button(
            enabled = passphrase.isNotEmpty() && !vm.busy,
            onClick = submit,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Unlock") }
    }
}

@Composable
private fun Vaults(vm: DernViewModel) {
    val all = vm.vaults
    if (all.isEmpty()) {
        Centered {
            Text(if (vm.busy) "Opening vaults…" else "No vaults yet.")
        }
        return
    }
    LazyColumn(Modifier.fillMaxSize()) {
        items(all, key = { it.reference }) { vault -> VaultRow(vault) { vm.openVault(vault) } }
    }
}

@Composable
private fun VaultRow(vault: VaultSummary, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(vault.name) },
        supportingContent = {
            val count = if (vault.itemCount == 1u) "1 item" else "${vault.itemCount} items"
            Text(
                listOfNotNull(
                    count,
                    vault.role.takeIf { it.isNotEmpty() && it != "owner" },
                    "${vault.warnings.size} warning(s)".takeIf { vault.warnings.isNotEmpty() },
                ).joinToString(" · "),
            )
        },
        trailingContent = {
            if (vault.warnings.isNotEmpty()) Icon(Icons.Filled.Warning, contentDescription = "Warnings")
        },
        modifier = Modifier.clickable(onClick = onClick),
    )
    HorizontalDivider()
}

@Composable
private fun Items(vm: DernViewModel, vault: VaultSummary) {
    var query by rememberSaveable(vault.reference) { mutableStateOf("") }
    val q = query.trim().lowercase()
    val list = if (q.isEmpty()) {
        vm.items
    } else {
        vm.items.filter { it.name.lowercase().contains(q) || it.kind.lowercase().contains(q) }
    }
    LazyColumn(Modifier.fillMaxSize()) {
        if (vm.items.size > 5) {
            item {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    label = { Text("Search") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                )
            }
        }
        if (vault.warnings.isNotEmpty()) {
            item {
                Card(Modifier.fillMaxWidth().padding(12.dp)) {
                    Column(Modifier.padding(12.dp)) {
                        Text("Warnings", fontWeight = FontWeight.Bold)
                        vault.warnings.forEach { Text("• $it", style = MaterialTheme.typography.bodySmall) }
                    }
                }
            }
        }
        if (list.isEmpty() && !vm.busy) {
            item { Text(if (q.isEmpty()) "No items." else "Nothing matches.", modifier = Modifier.padding(24.dp)) }
        }
        items(list, key = { it.name }) { entry -> ItemRow(entry) { vm.openItem(vault, entry.name) } }
    }
}

@Composable
private fun ItemRow(item: ItemSummary, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(item.name) },
        supportingContent = { Text(item.kind, fontFamily = FontFamily.Monospace) },
        trailingContent = {
            if (item.needsRotation) Icon(Icons.Filled.Warning, contentDescription = "Needs rotation")
        },
        modifier = Modifier.clickable(onClick = onClick),
    )
    HorizontalDivider()
}

@Composable
private fun ItemScreen(item: ItemDetail?) {
    if (item == null) {
        Centered { CircularProgressIndicator() }
        return
    }
    Form {
        Text(
            "${item.kind} · version ${item.version}",
            fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall,
        )
        if (item.needsRotation) {
            Card(Modifier.fillMaxWidth()) {
                Text(
                    "Someone who could read this item lost access. Rotate it at its source.",
                    modifier = Modifier.padding(12.dp),
                )
            }
        }
        item.fields.forEach { field ->
            if (field.key == "totp") {
                TotpRow(field.value) { context, code -> copy(context, "One-time code", code, sensitive = true) }
            } else {
                FieldRow(field.key, field.value)
            }
        }
        item.notes?.takeIf { it.isNotBlank() }?.let { notes ->
            Text("Notes", style = MaterialTheme.typography.labelLarge)
            SelectionContainer { Text(notes) }
        }
    }
}

@Composable
private fun FieldRow(key: String, value: String) {
    val context = LocalContext.current
    var shown by remember(key) { mutableStateOf(false) }
    Column {
        Text(key, style = MaterialTheme.typography.labelLarge)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (shown) value else "•".repeat(value.length.coerceIn(6, 16)),
                fontFamily = FontFamily.Monospace,
                modifier = Modifier.weight(1f),
            )
            IconButton(onClick = { shown = !shown }) {
                Icon(
                    if (shown) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                    contentDescription = if (shown) "Hide" else "Show",
                )
            }
            IconButton(onClick = { copy(context, key, value, sensitive = true) }) {
                Icon(Icons.Filled.ContentCopy, contentDescription = "Copy")
            }
        }
    }
}

@Composable
private fun Account(vm: DernViewModel) {
    val context = LocalContext.current
    Form {
        vm.account?.let { a ->
            Labelled("Account", a.did)
            Labelled("This device", "${a.deviceName} (${a.deviceId})")
        }
        vm.anchor?.let { anchor ->
            Text("Trust anchor", style = MaterialTheme.typography.labelLarge)
            Card(Modifier.fillMaxWidth()) {
                SelectionContainer {
                    Text(
                        anchor,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(12.dp),
                    )
                }
            }
            Text("Fingerprint", style = MaterialTheme.typography.labelLarge)
            Text(groupFingerprint(anchor.substringAfter('#')), fontFamily = FontFamily.Monospace)
            OutlinedButton(onClick = { copy(context, "Trust anchor", anchor, sensitive = false) }) {
                Text("Copy trust anchor")
            }
        }
        Text("Autofill", style = MaterialTheme.typography.titleMedium)
        Text(
            "Let Dern fill logins in other apps and in browsers, and offer to save new ones.",
            style = MaterialTheme.typography.bodySmall,
        )
        OutlinedButton(onClick = { chooseAutofillService(context) }) { Text("Use Dern for autofill") }
        if (vm.devices.isNotEmpty()) {
            Text("Devices", style = MaterialTheme.typography.titleMedium)
            vm.devices.forEach { DeviceRow(it) }
        }
        Button(onClick = vm::startAddDevice, modifier = Modifier.fillMaxWidth()) {
            Text("Add a device")
        }
        UnlockSettings(vm)
    }
}

/** Switches between the passphrase and the fingerprint or screen lock. */
@Composable
private fun UnlockSettings(vm: DernViewModel) {
    Text("Unlocking", style = MaterialTheme.typography.titleMedium)
    when (vm.unlockMethod) {
        UnlockMethod.DEVICE_KEY -> {
            var choosing by remember { mutableStateOf(false) }
            var passphrase by remember { mutableStateOf("") }
            var confirm by remember { mutableStateOf("") }
            Text("With your fingerprint or screen lock.", style = MaterialTheme.typography.bodyMedium)
            if (!choosing) {
                OutlinedButton(onClick = { choosing = true }, modifier = Modifier.fillMaxWidth()) {
                    Text("Use a passphrase instead")
                }
            } else {
                SecretField(passphrase, { passphrase = it }, "New passphrase for this phone")
                SecretField(
                    confirm,
                    { confirm = it },
                    "Passphrase again",
                    isError = confirm.isNotEmpty() && confirm != passphrase,
                )
                Button(
                    enabled = passphrase.length >= 8 && passphrase == confirm && !vm.busy,
                    onClick = {
                        vm.usePassphrase(passphrase)
                        choosing = false
                        passphrase = ""
                        confirm = ""
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) { Text("Use this passphrase") }
            }
        }
        UnlockMethod.PASSPHRASE -> {
            Text("With a passphrase.", style = MaterialTheme.typography.bodyMedium)
            if (vm.keystoreAvailable) {
                OutlinedButton(
                    enabled = !vm.busy,
                    onClick = vm::useKeystore,
                    modifier = Modifier.fillMaxWidth(),
                ) { Text("Use fingerprint or screen lock instead") }
            }
        }
        null -> {}
    }
}

@Composable
private fun Labelled(label: String, value: String) {
    Column {
        Text(label, style = MaterialTheme.typography.labelLarge)
        SelectionContainer { Text(value, fontFamily = FontFamily.Monospace, fontSize = 13.sp) }
    }
}

@Composable
private fun DeviceRow(device: DeviceSummary) {
    ListItem(
        headlineContent = { Text(device.name + if (device.thisDevice) " (this phone)" else "") },
        supportingContent = { Text("${device.kind} · ${device.id}", fontFamily = FontFamily.Monospace) },
    )
}

/** Opens the system screen that picks the autofill service, with Dern selected. */
private fun chooseAutofillService(context: Context) {
    val intent = Intent(android.provider.Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE)
        .setData(Uri.parse("package:${context.packageName}"))
    try {
        context.startActivity(intent)
    } catch (e: android.content.ActivityNotFoundException) {
        context.startActivity(Intent(android.provider.Settings.ACTION_SETTINGS))
    }
}

private fun openLink(context: Context, url: String) {
    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
}

/** Copies to the clipboard. Secrets are marked sensitive and cleared after a minute. */
internal fun copy(context: Context, label: String, value: String, sensitive: Boolean) {
    val clipboard = context.getSystemService(ClipboardManager::class.java)
    val clip = ClipData.newPlainText(label, value)
    if (sensitive) {
        clip.description.extras = PersistableBundle().apply {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
            } else {
                putBoolean("android.content.extra.IS_SENSITIVE", true)
            }
        }
    }
    clipboard.setPrimaryClip(clip)
    if (sensitive) {
        Handler(Looper.getMainLooper()).postDelayed({
            val current = clipboard.primaryClip
            if (current != null && current.itemCount > 0 && current.getItemAt(0).text?.toString() == value) {
                clipboard.clearPrimaryClip()
            }
        }, CLEAR_CLIPBOARD_MS)
    }
    // Android 13 and later show their own confirmation.
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
        Toast.makeText(context, "Copied", Toast.LENGTH_SHORT).show()
    }
}

private const val CLEAR_CLIPBOARD_MS = 60_000L

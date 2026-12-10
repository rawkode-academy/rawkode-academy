package academy.rawkode.dern.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Block
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.Devices
import androidx.compose.material.icons.filled.Dns
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.GroupAdd
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.credentials.CredentialManager
import academy.rawkode.dern.ClipboardHelper
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.OAuthKeepAliveService
import academy.rawkode.dern.Screen
import academy.rawkode.dern.autofill.ChromeAutofillHelper
import academy.rawkode.dern.autofill.ChromeThirdPartyMode
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.security.IntegrityGuard

@Composable
fun DernApp(vm: DernViewModel) {
    val context = LocalContext.current
    DernTheme {
        BackHandler(enabled = vm.screen.canGoBack()) { vm.back() }
        val screen = vm.screen
        var newVault by remember { mutableStateOf(false) }
        val snackbar = remember { SnackbarHostState() }
        Scaffold(
            topBar = { TopBar(vm, screen) },
            snackbarHost = { SnackbarHost(snackbar) },
            floatingActionButton = {
                if (screen is Screen.Items && screen.vault.role != "reader") {
                    ExtendedFloatingActionButton(
                        onClick = { vm.newItem(screen.vault) },
                        icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                        text = { Text("New item") },
                    )
                } else if (screen == Screen.Vaults) {
                    ExtendedFloatingActionButton(
                        onClick = { newVault = true },
                        icon = { Icon(Icons.Filled.Add, contentDescription = null) },
                        text = { Text("New vault") },
                    )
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
                // Lists show their own refresh indicator.
                if (vm.busy && screen != Screen.Vaults && screen !is Screen.Items) {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                when (screen) {
                    Screen.Loading -> Centered { CircularProgressIndicator() }
                    Screen.Welcome -> Welcome(vm)
                    is Screen.SetupForm -> SetupForm(vm, screen.recover)
                    Screen.CreateAccount -> CreateAccountScreen(vm)
                    is Screen.EmergencyKit -> EmergencyKitScreen(vm, screen.result)
                    Screen.SettingUp -> SettingUp(vm)
                    Screen.Locked -> Locked(vm)
                    Screen.Vaults -> Vaults(vm)
                    is Screen.Items -> Items(vm, screen.vault)
                    is Screen.Item -> ItemScreen(vm, screen.vault, vm.item)
                    is Screen.EditItem -> ItemEditor(vm, screen.vault, screen.name)
                    is Screen.ItemHistory -> ItemHistoryScreen(vm, screen.vault, screen.name)
                    is Screen.Members -> MembersScreen(vm, screen.vault)
                    Screen.Account -> Account(vm)
                    Screen.AddDevice -> AddDevice(vm)
                    Screen.TrashArchive -> TrashArchiveScreen(vm)
                    Screen.Outbox -> OutboxScreen(vm)
                    Screen.Watchtower -> WatchtowerScreen(vm)
                }
            }
        }
        LaunchedEffect(vm.reauthSignInUrl) {
            vm.reauthSignInUrl?.let { openLink(context, it) }
        }
        vm.reauthSignInUrl?.let { url ->
            AlertDialog(
                onDismissRequest = vm::cancelReauthorize,
                title = { Text("Sign in again") },
                text = {
                    Column(
                        Modifier
                            .heightIn(max = 420.dp)
                            .verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text("Approve Dern in your browser, then return to Dern.")
                        ManualOAuthCallbackSection(vm, urlKey = url)
                    }
                },
                confirmButton = {
                    TextButton(onClick = { openLink(context, url) }) {
                        Text("Open sign-in page again")
                    }
                },
                dismissButton = {
                    TextButton(onClick = vm::cancelReauthorize) {
                        Text("Cancel")
                    }
                },
            )
        }
        LaunchedEffect(vm.pdsPurgeSignInUrl) {
            vm.pdsPurgeSignInUrl?.let { openLink(context, it) }
        }
        vm.pdsPurgeSignInUrl?.let { url ->
            AlertDialog(
                onDismissRequest = vm::clearPdsPurgeState,
                title = { Text("Sign in to reset Dern data") },
                text = {
                    Column(
                        Modifier
                            .heightIn(max = 420.dp)
                            .verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text("Approve Dern in your browser to inspect or delete PDS records, then return to Dern.")
                        ManualOAuthCallbackSection(vm, urlKey = url)
                    }
                },
                confirmButton = {
                    TextButton(onClick = { openLink(context, url) }) {
                        Text("Open sign-in page again")
                    }
                },
                dismissButton = {
                    TextButton(onClick = vm::clearPdsPurgeState) {
                        Text("Cancel")
                    }
                },
            )
        }
        LaunchedEffect(vm.error) {
            val message = vm.error ?: return@LaunchedEffect
            snackbar.showSnackbar(message, actionLabel = "OK", duration = SnackbarDuration.Long)
            vm.dismissError()
        }
        LaunchedEffect(vm.notice) {
            val message = vm.notice ?: return@LaunchedEffect
            snackbar.showSnackbar(message, duration = SnackbarDuration.Short)
            vm.dismissNotice()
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
    is Screen.Item, is Screen.EditItem, is Screen.ItemHistory, is Screen.Items,
    is Screen.Members, Screen.Account, Screen.AddDevice, is Screen.SetupForm,
    Screen.CreateAccount, Screen.SettingUp, Screen.TrashArchive, Screen.Outbox,
    Screen.Watchtower -> true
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
        is Screen.ItemHistory -> "${screen.name} · history"
        is Screen.Members -> "${screen.vault.name} · members"
        Screen.Account -> "Account"
        Screen.AddDevice -> "Add a device"
        is Screen.SetupForm -> if (screen.recover) "Recover" else "Pair"
        Screen.CreateAccount -> "Create account"
        is Screen.EmergencyKit -> "Emergency Kit"
        Screen.SettingUp -> "Setting up"
        Screen.TrashArchive -> "Trash & Archive"
        Screen.Outbox -> "Offline Outbox"
        Screen.Watchtower -> "Watchtower"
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
    val canWrite = screen.vault.role == "owner" || screen.vault.role == "writer"
    IconButton(onClick = { vm.openItemHistory(screen.vault, screen.name) }) {
        Icon(Icons.Filled.History, contentDescription = "Version history")
    }
    if (screen.vault.role == "owner" && !item.trashed) {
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
    if (canWrite && !item.trashed) {
        IconButton(onClick = { vm.editItem(screen.vault, screen.name) }) {
            Icon(Icons.Filled.Edit, contentDescription = "Edit")
        }
        IconButton(onClick = { confirming = true }) {
            Icon(Icons.Filled.Delete, contentDescription = "Move to Trash")
        }
    }
    if (confirming) {
        ConfirmDelete(
            item,
            shared = item.vault != screen.vault.reference,
            onConfirm = {
                confirming = false
                if (item.vault != screen.vault.reference) {
                    vm.deleteItem(screen.vault, screen.name)
                } else {
                    vm.trashItem(screen.vault, item.itemId.ifEmpty { screen.name })
                }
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SetupForm(vm: DernViewModel, recover: Boolean) {
    var handle by rememberSaveable { mutableStateOf("") }
    var deviceName by rememberSaveable { mutableStateOf(vm.defaultDeviceName) }
    var use2skdRecover by rememberSaveable { mutableStateOf(true) }
    var masterPassword by remember { mutableStateOf("") }
    var secretKey by remember { mutableStateOf("") }
    var kit by remember { mutableStateOf("") }
    var passphrase by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var ticket by remember { mutableStateOf<String?>(null) }
    val scan = rememberTicketScanner { ticket = it }
    val scanSecretKey = rememberSecretKeyScanner { secretKey = it }
    val keystoreAvailable = remember { vm.keystoreAvailable }
    val strongBiometricAvailable = remember { vm.strongBiometricAvailable }
    var useKeystore by rememberSaveable { mutableStateOf(keystoreAvailable) }
    var invalidateOnNewBiometric by rememberSaveable { mutableStateOf(false) }
    val effectiveKeystore = keystoreAvailable && useKeystore
    val mismatch = confirm.isNotEmpty() && confirm != passphrase
    val recoverReady = if (use2skdRecover) {
        masterPassword.isNotEmpty() && secretKey.isNotBlank()
    } else {
        kit.isNotBlank()
    }
    val ready = handle.isNotBlank() && deviceName.isNotBlank() &&
        (effectiveKeystore || (passphrase.length >= 8 && passphrase == confirm)) &&
        (!recover || recoverReady)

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
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = use2skdRecover,
                    onClick = { use2skdRecover = true },
                    label = { Text("Master Password + Secret Key") },
                )
                FilterChip(
                    selected = !use2skdRecover,
                    onClick = { use2skdRecover = false },
                    label = { Text("Legacy Recovery Kit") },
                )
            }
            if (use2skdRecover) {
                SecretField(masterPassword, { masterPassword = it }, "Master Password")
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = secretKey,
                        onValueChange = { secretKey = it },
                        label = { Text("Secret Key (DERN-A1-...)") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = scanSecretKey) {
                        Icon(Icons.Filled.QrCodeScanner, contentDescription = "Scan Secret Key QR")
                    }
                }
            } else {
                SecretField(kit, { kit = it }, "Recovery kit")
            }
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
        if (keystoreAvailable) {
            Text("How to unlock this phone", style = MaterialTheme.typography.labelLarge)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = useKeystore,
                    onClick = { useKeystore = true },
                    label = { Text("Fingerprint or screen lock") },
                )
                FilterChip(
                    selected = !useKeystore,
                    onClick = { useKeystore = false },
                    label = { Text("Passphrase") },
                )
            }
        }
        if (effectiveKeystore) {
            Text(
                "You'll unlock Dern with your fingerprint or screen lock. A key in this " +
                    "phone's secure hardware seals Dern's keys and never leaves it.",
                style = MaterialTheme.typography.bodySmall,
            )
            if (strongBiometricAvailable) {
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                    Column(Modifier.weight(1f)) {
                        Text("Require re-pairing if biometrics change", style = MaterialTheme.typography.bodyMedium)
                        Text(
                            "Invalidates this device's key if a new fingerprint or face is enrolled.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = invalidateOnNewBiometric,
                        onCheckedChange = { invalidateOnNewBiometric = it },
                    )
                }
            }
        } else {
            SecretField(passphrase, { passphrase = it }, "New passphrase for this phone")
            SecretField(confirm, { confirm = it }, "Passphrase again", isError = mismatch)
            Text(
                "The passphrase seals this phone's keys. It never leaves the phone, " +
                    "and at least eight characters are needed.",
                style = MaterialTheme.typography.bodySmall,
            )
        }
        Button(
            enabled = ready,
            onClick = {
                val secret = if (effectiveKeystore) null else passphrase
                when {
                    recover && use2skdRecover ->
                        vm.recover2skd(handle, masterPassword, secretKey.trim(), deviceName, secret, invalidateOnNewBiometric)
                    recover ->
                        vm.recover(handle, kit, deviceName, secret, invalidateOnNewBiometric)
                    else ->
                        vm.pair(handle, deviceName, secret, invalidateOnNewBiometric, ticket)
                }
            },
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Sign in") }
    }
}

@Composable
internal fun SecretField(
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
        if (p.ticket == null && p.pairingCode == null) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        p.signInUrl?.takeIf { p.ticket == null && p.pairingCode == null }?.let { url ->
            OutlinedButton(onClick = { openLink(context, url) }, modifier = Modifier.fillMaxWidth()) {
                Text("Open the sign-in page again")
            }
            Text(
                "After you approve, come back to Dern.",
                style = MaterialTheme.typography.bodySmall,
            )
            ManualOAuthCallbackSection(vm, urlKey = url)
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
            if (p.awaitingApproval) {
                Text(
                    "Only approve if the other device shows this exact code.",
                    style = MaterialTheme.typography.bodySmall,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { vm.decideJoiner(true) }) { Text("Codes match, approve") }
                    OutlinedButton(onClick = { vm.decideJoiner(false) }) { Text("Reject") }
                }
            } else {
                LinearProgressIndicator(Modifier.fillMaxWidth())
            }
        }
        TextButton(onClick = vm::cancelSetup) { Text("Cancel") }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Account(vm: DernViewModel) {
    val context = LocalContext.current
    var autofillOn by remember { mutableStateOf(isAutofillService(context)) }
    var chromeChannels by remember { mutableStateOf(ChromeAutofillHelper.inspectInstalledChrome(context)) }
    val tamperReport = remember { IntegrityGuard.inspect(context) }
    var revokingDevice by remember { mutableStateOf<DeviceSummary?>(null) }
    var exportingKit by remember { mutableStateOf(false) }

    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) {
        lifecycle.currentStateFlow.collect {
            if (it == androidx.lifecycle.Lifecycle.State.RESUMED) {
                autofillOn = isAutofillService(context)
                chromeChannels = ChromeAutofillHelper.inspectInstalledChrome(context)
            }
        }
    }

    val chromeNeedsSetup = chromeChannels.filter { it.mode != ChromeThirdPartyMode.ENABLED }
    val chromeEnabled = chromeChannels.isNotEmpty() && chromeNeedsSetup.isEmpty()

    Form {
        SectionHeader("Autofill & Passkeys")
        Surface(
            shape = MaterialTheme.shapes.large,
            color = if (autofillOn) MaterialTheme.colorScheme.surfaceContainerLow else MaterialTheme.colorScheme.primaryContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    if (autofillOn) "Dern fills logins, cards, and identities" else "Let Dern fill your credentials",
                    style = MaterialTheme.typography.titleMedium,
                )
                Text(
                    if (autofillOn) {
                        "Logins, payment cards, and identities appear in your keyboard or dropdown."
                    } else {
                        "Dern suggests logins, cards, and identities without revealing secrets until you tap."
                    },
                    style = MaterialTheme.typography.bodyMedium,
                )
                when {
                    chromeEnabled -> Text(
                        "Chrome third-party autofill is enabled.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    chromeNeedsSetup.any { it.mode == ChromeThirdPartyMode.DISABLED } -> Text(
                        "Chrome is still using its built-in autofill. Turn on \"Autofill using another service\" so Dern appears in Gboard for websites.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                    chromeNeedsSetup.isNotEmpty() -> Text(
                        "In Chrome, turn on Settings › Autofill services › Autofill using another service so websites reach Dern.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    autofillOn -> Text(
                        "In Chrome, also choose Settings › Autofill services › Autofill using another service.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (autofillOn) {
                    Text(
                        "Not seeing suggestions above Gboard? Check Gboard › Text correction › Show suggestion strip.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (!autofillOn) {
                        Button(onClick = { chooseAutofillService(context) }) { Text("Turn on autofill") }
                    }
                    chromeNeedsSetup.forEach { ch ->
                        OutlinedButton(onClick = { ChromeAutofillHelper.openChromeAutofillSettings(context, ch.packageName) }) {
                            Text("Enable in ${ch.displayName}")
                        }
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                        OutlinedButton(onClick = { openCredentialProviderSettings(context) }) {
                            Icon(Icons.Filled.Key, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.size(6.dp))
                            Text("Passkey provider settings")
                        }
                    }
                }
            }
        }

        UnlockSettings(vm)

        if (vm.accounts.size > 1) {
            SectionHeader("Accounts on this device")
            vm.accounts.forEach { profile ->
                ListRow(
                    title = profile.label + if (profile.active) " (active)" else "",
                    subtitle = profile.handle ?: profile.did,
                    leading = { Icon(Icons.Filled.AccountCircle, contentDescription = null) },
                    onClick = if (profile.active) null else {
                        { vm.switchAccount(profile.did) }
                    },
                )
            }
        }

        SectionHeader("Devices")
        vm.devices.forEach { dev ->
            DeviceRow(
                device = dev,
                onRevoke = if (!dev.thisDevice && !dev.revoked) {
                    {
                        revokingDevice = dev
                        vm.previewRevokeDevice(dev.id)
                    }
                } else {
                    null
                },
            )
        }
        OutlinedButton(onClick = vm::startAddDevice, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Filled.Add, contentDescription = null)
            Spacer(Modifier.size(8.dp))
            Text("Add a device")
        }

        SectionHeader("Backup & Emergency Kit")
        OutlinedButton(onClick = { exportingKit = true }, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Filled.Download, contentDescription = null)
            Spacer(Modifier.size(8.dp))
            Text("Export Emergency Kit PDF")
        }

        SectionHeader("Account & Integrity")
        vm.account?.let { a ->
            Labelled("Account", a.did)
            Labelled("This device", "${a.deviceName} (${a.deviceId})")
        }
        Surface(
            shape = MaterialTheme.shapes.medium,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.VerifiedUser, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.size(10.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        if (tamperReport.clean) "Runtime integrity check passed" else "Runtime notes: ${tamperReport.issues.joinToString(", ")}",
                        style = MaterialTheme.typography.bodySmall,
                    )
                    tamperReport.signatureDigestSha256?.let { sig ->
                        Text(
                            "APK SHA-256: ${sig.take(16)}…",
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
        OutlinedButton(
            enabled = !vm.busy,
            onClick = vm::reauthorize,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (vm.sessionExpired) "Sign in again (session expired)" else "Refresh PDS sign-in")
        }
        vm.anchor?.let { anchor ->
            Text("Fingerprint", style = MaterialTheme.typography.labelLarge)
            Text(groupFingerprint(anchor.substringAfter('#')), fontFamily = FontFamily.Monospace)
            Text("Trust anchor", style = MaterialTheme.typography.labelLarge)
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                SelectionContainer {
                    Text(
                        anchor,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(12.dp),
                    )
                }
            }
            OutlinedButton(onClick = { copy(context, "Trust anchor", anchor, sensitive = false) }) {
                Icon(Icons.Filled.ContentCopy, contentDescription = null)
                Spacer(Modifier.size(8.dp))
                Text("Copy trust anchor")
            }
        }
        vm.lastRevokeResult?.let { res ->
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        "Device revoked · ${res.rotatedVaults.size} vault key(s) rotated" +
                            if (res.cascadeRevokedIds.isNotEmpty()) " · ${res.cascadeRevokedIds.size} dependent device(s) cascaded" else "",
                        style = MaterialTheme.typography.bodySmall,
                    )
                    if (res.failedVaults.isNotEmpty()) {
                        Text(
                            "Failed rotations: ${res.failedVaults.joinToString(", ")}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                        )
                    }
                }
            }
        }

        SectionHeader("Danger Zone")
        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.errorContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "Delete all Dern data from PDS",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                )
                Text(
                    "Permanently deletes your Dern public records, owned vaults, and pairing spaces from your PDS, " +
                        "revokes this session, and resets local keys and database on this phone. " +
                        "Shared vaults owned by others remain intact.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                )
                Button(
                    enabled = !vm.busy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                    onClick = vm::previewPurgePds,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Filled.DeleteForever, contentDescription = null)
                    Spacer(Modifier.size(8.dp))
                    Text(if (vm.pdsPurgeLoading) "Inspecting PDS…" else "Delete all Dern data from PDS")
                }
            }
        }
    }

    LaunchedEffect(vm.lastRevokeResult) {
        if (vm.lastRevokeResult != null) revokingDevice = null
    }

    revokingDevice?.let { target ->
        RevokeDeviceDialog(
            vm = vm,
            device = target,
            preview = vm.revokePreview?.takeIf { it.targetId == target.id },
            onDismiss = {
                revokingDevice = null
                vm.clearRevokeState()
            },
        )
    }
    if (exportingKit) {
        ExportEmergencyKitDialog(vm) { exportingKit = false }
    }
    vm.pdsPurgePreview?.takeIf { !vm.pdsPurgeFromSignIn }?.let { summary ->
        PdsPurgeConfirmDialog(
            summary = summary,
            wipeLocal = true,
            busy = vm.busy,
            onConfirm = vm::purgePdsAndReset,
            onDismiss = vm::clearPdsPurgeState,
        )
    }
}

/** Whether Dern is the phone's autofill service. */
private fun isAutofillService(context: Context): Boolean =
    context.getSystemService(android.view.autofill.AutofillManager::class.java)?.hasEnabledAutofillServices() == true

private fun openCredentialProviderSettings(context: Context) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return
    try {
        CredentialManager.create(context).createSettingsPendingIntent().send()
    } catch (_: Exception) {
        runCatching {
            context.startActivity(Intent("android.settings.CREDENTIAL_PROVIDER"))
        }.onFailure {
            context.startActivity(Intent(android.provider.Settings.ACTION_SETTINGS))
        }
    }
}

/** Switches between the passphrase and the fingerprint or screen lock. */
@Composable
private fun UnlockSettings(vm: DernViewModel) {
    SectionHeader("Unlocking")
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
            var invalidateOnNewBiometric by remember { mutableStateOf(false) }
            Text("With a passphrase.", style = MaterialTheme.typography.bodyMedium)
            if (vm.keystoreAvailable) {
                if (vm.strongBiometricAvailable) {
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.weight(1f)) {
                            Text("Require re-pairing if biometrics change", style = MaterialTheme.typography.bodyMedium)
                            Text(
                                "Invalidates the hardware key if new fingerprints or faces are added.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Switch(
                            checked = invalidateOnNewBiometric,
                            onCheckedChange = { invalidateOnNewBiometric = it },
                        )
                    }
                }
                OutlinedButton(
                    enabled = !vm.busy,
                    onClick = { vm.useKeystore(invalidateOnNewBiometric) },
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
private fun DeviceRow(device: DeviceSummary, onRevoke: (() -> Unit)?) {
    val lineage = when {
        device.revoked -> "Revoked"
        device.issuerName != null -> "Added by ${device.issuerName}"
        device.issuerId != null -> "Added by ${device.issuerId}"
        else -> "Root-certified"
    }
    ListRow(
        title = device.name + if (device.thisDevice) " (this phone)" else "",
        subtitle = "${device.kind} · $lineage · ${device.id}",
        leading = {
            Icon(
                when {
                    device.revoked -> Icons.Filled.Block
                    device.kind == "machine" -> Icons.Filled.Dns
                    else -> Icons.Filled.Devices
                },
                contentDescription = null,
                tint = if (device.revoked) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        trailing = if (onRevoke != null) {
            { TextButton(onClick = onRevoke) { Text("Revoke", color = MaterialTheme.colorScheme.error) } }
        } else {
            null
        },
        onClick = null,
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

@Composable
private fun ManualOAuthCallbackSection(vm: DernViewModel, urlKey: String) {
    var callbackUrl by remember(urlKey) { mutableStateOf("") }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            "Browser couldn't reach 127.0.0.1?",
            style = MaterialTheme.typography.titleSmall,
        )
        Text(
            "If your browser failed to load the http://127.0.0.1:.../callback page, copy the full URL from its address bar and paste it below:",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedTextField(
            value = callbackUrl,
            onValueChange = { callbackUrl = it },
            label = { Text("Callback URL") },
            placeholder = { Text("http://127.0.0.1:.../callback?code=...&state=...") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Uri,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Done,
            ),
            modifier = Modifier.fillMaxWidth(),
        )
        vm.oauthCallbackError?.let { err ->
            Text(
                err,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
        OutlinedButton(
            onClick = { vm.submitOAuthCallback(callbackUrl) },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text("Complete sign-in")
        }
    }
}

private fun openLink(context: Context, url: String) {
    val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
    if (uri.scheme?.lowercase() != "https") return
    OAuthKeepAliveService.start(context.applicationContext)
    val intent = Intent(Intent.ACTION_VIEW, uri).apply {
        putExtras(Bundle().apply { putBinder("android.support.customtabs.extra.SESSION", null) })
    }
    try {
        context.startActivity(intent)
    } catch (e: android.content.ActivityNotFoundException) {
        // No browser installed to open OAuth link.
    }
}

/** Copies to the clipboard. Secrets are marked sensitive and cleared after a minute or on lock. */
internal fun copy(context: Context, label: String, value: String, sensitive: Boolean) {
    ClipboardHelper.copy(context, label, value, sensitive)
}

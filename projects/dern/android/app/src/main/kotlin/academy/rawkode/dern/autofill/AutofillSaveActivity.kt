package academy.rawkode.dern.autofill

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.ViewModel
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillSaveTarget
import academy.rawkode.dern.ui.DernTheme
import academy.rawkode.dern.ui.ItemAvatar
import academy.rawkode.dern.ui.Sheet
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** Holds the single-use [PendingSave] across configuration changes and wipes it when cleared. */
class SavePayloadViewModel : ViewModel() {
    var consumed = false
        private set
    var payload: PendingSave? = null
        private set

    fun takeOnce(token: String?): PendingSave? {
        if (!consumed) {
            consumed = true
            payload = PendingSaveRegistry.take(token)
        }
        return payload
    }

    fun wipe() {
        payload?.wipe()
        payload = null
    }

    override fun onCleared() {
        wipe()
        super.onCleared()
    }
}

/** Saves a login that the user typed into another app or page. */
class AutofillSaveActivity : FragmentActivity() {
    private val saveVm: SavePayloadViewModel by viewModels()
    private lateinit var app: DernApplication

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            window.setHideOverlayWindows(true)
        }
        window.decorView.filterTouchesWhenObscured = true
        window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS

        app = application as DernApplication
        app.checkAutoLockDeadline()
        val payload = saveVm.takeOnce(intent.getStringExtra(EXTRA_SAVE_TOKEN))
        if (payload == null) {
            finish()
            return
        }
        val target = autofillSaveTarget(
            payload.webDomain,
            payload.webScheme,
            payload.packageName,
            payload.certSha256,
        )
        val username = payload.username.orEmpty()
        val password = String(payload.password)
        setContent {
            DernTheme {
                SaveFlow(
                    app = app,
                    client = app.client,
                    suggestedName = target.name,
                    url = target.url,
                    typedUsername = username,
                    typedPassword = password,
                    onDone = {
                        saveVm.wipe()
                        finish()
                    },
                )
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (app.checkAutoLockDeadline()) {
            saveVm.wipe()
            finish()
        }
    }

    companion object {
        private const val EXTRA_SAVE_TOKEN = "saveToken"

        fun intent(context: Context, token: String): Intent =
            Intent(context, AutofillSaveActivity::class.java).putExtra(EXTRA_SAVE_TOKEN, token)
    }
}

@Composable
private fun SaveFlow(
    app: DernApplication,
    client: DernClient,
    suggestedName: String,
    url: String,
    typedUsername: String,
    typedPassword: String,
    onDone: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val lockEpoch by app.lockEpoch.collectAsState()
    val seenEpoch = remember { mutableStateOf(lockEpoch) }
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var vaults by remember { mutableStateOf<List<VaultSummary>?>(null) }
    var vault by remember { mutableStateOf<VaultSummary?>(null) }
    var name by remember { mutableStateOf(suggestedName) }
    var username by remember { mutableStateOf(typedUsername) }
    var password by remember { mutableStateOf(typedPassword) }
    var existingNames by remember { mutableStateOf<Set<String>>(emptySet()) }
    var existingItem by remember { mutableStateOf<ItemDetail?>(null) }
    var confirmOverwrite by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var showPassword by remember { mutableStateOf(false) }

    LaunchedEffect(lockEpoch) {
        if (lockEpoch != seenEpoch.value) {
            seenEpoch.value = lockEpoch
            password = ""
            username = ""
            onDone()
        }
    }

    LaunchedEffect(Unit) { unlocked = client.status() == DeviceStatus.UNLOCKED }
    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        try {
            val writable = client.writableVaults()
            vaults = writable
            vault = writable.firstOrNull { it.name == "Personal" } ?: writable.firstOrNull()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    LaunchedEffect(unlocked, vault?.reference) {
        if (unlocked != true) return@LaunchedEffect
        val v = vault ?: return@LaunchedEffect
        existingNames = runCatching { client.items(v.reference).map { it.name }.toSet() }.getOrDefault(emptySet())
    }

    LaunchedEffect(unlocked, vault?.reference, name.trim(), existingNames) {
        confirmOverwrite = false
        val v = vault
        val trimmed = name.trim()
        existingItem = if (unlocked == true && v != null && trimmed in existingNames) {
            runCatching { client.item(v.reference, trimmed) }.getOrNull()
        } else {
            null
        }
    }

    fun performSave(target: VaultSummary) {
        busy = true
        scope.launch {
            try {
                val input = mergeLoginItem(
                    existing = existingItem,
                    name = name.trim(),
                    username = username.trim(),
                    password = password,
                    url = url,
                )
                client.putItem(target.reference, input)
                LoginIndex.clear()
                onDone()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                busy = false
            }
        }
    }

    Sheet(onDismiss = onDone) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when (unlocked) {
            null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            false -> Unlock(app, client, "To save this login") { unlocked = true }
            true -> {
                val list = vaults
                if (list == null) {
                    CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
                    return@Sheet
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ItemAvatar(name.ifBlank { suggestedName })
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(
                            if (existingItem != null) "Update in Dern?" else "Save to Dern?",
                            style = MaterialTheme.typography.titleLarge,
                        )
                        Text(
                            url,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Column(
                    Modifier
                        .weight(1f, fill = false)
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AutofillVaultPicker(list, vault) { vault = it }
                    OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(username, { username = it }, label = { Text("Username") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        label = { Text("Password") },
                        singleLine = true,
                        visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            autoCorrectEnabled = false,
                        ),
                        trailingIcon = {
                            IconButton(onClick = { showPassword = !showPassword }) {
                                Icon(
                                    if (showPassword) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                    contentDescription = if (showPassword) "Hide" else "Show",
                                )
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    val existing = existingItem
                    if (existing != null) {
                        Surface(
                            shape = MaterialTheme.shapes.medium,
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(
                                    "\"${existing.name}\" already exists in ${vault?.name ?: "this vault"}.",
                                    style = MaterialTheme.typography.labelLarge,
                                )
                                Text(
                                    "Updating replaces its password while preserving TOTP, notes, and other fields.",
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                        }
                    }
                }
                if (confirmOverwrite && existingItem != null) {
                    val target = vault
                    Text(
                        "Confirm updating \"${existingItem?.name}\"?",
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.error,
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        OutlinedButton(onClick = { confirmOverwrite = false }) { Text("Back") }
                        Button(
                            enabled = !busy && target != null && name.isNotBlank() && password.isNotEmpty(),
                            onClick = { target?.let { performSave(it) } },
                        ) { Text("Update existing") }
                    }
                } else {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        TextButton(onClick = onDone) { Text("Not now") }
                        Button(
                            enabled = !busy && vault != null && name.isNotBlank() && password.isNotEmpty(),
                            onClick = {
                                val target = vault ?: return@Button
                                if (existingItem != null) {
                                    confirmOverwrite = true
                                } else {
                                    performSave(target)
                                }
                            },
                        ) { Text(if (existingItem != null) "Update" else "Save") }
                    }
                }
            }
        }
    }
}

@Composable
internal fun AutofillVaultPicker(
    vaults: List<VaultSummary>,
    selected: VaultSummary?,
    onPick: (VaultSummary) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    if (vaults.isEmpty()) {
        Text("You cannot write to any vault.")
        return
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text("Vault", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(end = 12.dp))
        TextButton(onClick = { open = true }) {
            Text(selected?.name ?: "Choose")
            Icon(Icons.Filled.ArrowDropDown, contentDescription = "Choose a vault")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            vaults.forEach { v ->
                DropdownMenuItem(text = { Text(v.name) }, onClick = {
                    open = false
                    onPick(v)
                })
            }
        }
    }
}

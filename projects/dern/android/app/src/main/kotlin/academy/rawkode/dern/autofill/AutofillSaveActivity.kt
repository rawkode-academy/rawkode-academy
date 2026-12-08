package academy.rawkode.dern.autofill

import android.os.Bundle
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.IconButton
import androidx.compose.ui.Alignment
import androidx.compose.ui.text.input.VisualTransformation
import academy.rawkode.dern.ui.ItemAvatar
import academy.rawkode.dern.ui.Sheet
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.fragment.app.FragmentActivity
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillSaveTarget
import academy.rawkode.dern.ui.DernTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** Saves a login that the user typed into another app or page. */
class AutofillSaveActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        val client = (application as DernApplication).client
        val target = autofillSaveTarget(intent.getStringExtra(EXTRA_WEB_DOMAIN), intent.getStringExtra(EXTRA_PACKAGE))
        val username = intent.getStringExtra(EXTRA_USERNAME).orEmpty()
        val password = intent.getStringExtra(EXTRA_PASSWORD).orEmpty()
        setContent {
            DernTheme {
                SaveFlow(client, target.name, target.url, username, password, onDone = ::finish)
            }
        }
    }

    companion object {
        const val EXTRA_USERNAME = "username"
        const val EXTRA_PASSWORD = "password"
        const val EXTRA_WEB_DOMAIN = "webDomain"
        const val EXTRA_PACKAGE = "package"
    }
}

@Composable
private fun SaveFlow(
    client: DernClient,
    suggestedName: String,
    url: String,
    typedUsername: String,
    typedPassword: String,
    onDone: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var vaults by remember { mutableStateOf<List<VaultSummary>?>(null) }
    var vault by remember { mutableStateOf<VaultSummary?>(null) }
    var name by remember { mutableStateOf(suggestedName) }
    var username by remember { mutableStateOf(typedUsername) }
    var password by remember { mutableStateOf(typedPassword) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var showPassword by remember { mutableStateOf(false) }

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

    Sheet(onDismiss = onDone) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when (unlocked) {
            null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            false -> Unlock(client, "To save this login") { unlocked = true }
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
                        Text("Save to Dern?", style = MaterialTheme.typography.titleLarge)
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
                    VaultPicker(list, vault) { vault = it }
                    OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(username, { username = it }, label = { Text("Username") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(
                        password,
                        { password = it },
                        label = { Text("Password") },
                        singleLine = true,
                        visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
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
                    Text(
                        "Saving under a name the vault already has updates that item.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    TextButton(onClick = onDone) { Text("Not now") }
                    Button(
                        enabled = !busy && vault != null && name.isNotBlank() && password.isNotEmpty(),
                        onClick = {
                            val target = vault ?: return@Button
                            busy = true
                            scope.launch {
                                try {
                                    client.putItem(
                                        target.reference,
                                        ItemInput(
                                            name = name.trim(),
                                            kind = "#Login",
                                            fields = listOf(
                                                ItemField("username", username, false),
                                                ItemField("password", password, false),
                                                ItemField("url", url, false),
                                            ),
                                            notes = null,
                                        ),
                                    )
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
                        },
                    ) { Text("Save") }
                }
            }
        }
    }
}

@Composable
private fun VaultPicker(vaults: List<VaultSummary>, selected: VaultSummary?, onPick: (VaultSummary) -> Unit) {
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

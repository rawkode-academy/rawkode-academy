package academy.rawkode.dern.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultSummary

/** `#Login` reads as `Login`. */
internal fun kindLabel(kind: String): String = kind.removePrefix("#").ifEmpty { kind }

/** Dern's mark in a tinted circle, for the welcome and lock screens. */
@Composable
private fun LogoBadge(icon: ImageVector) {
    Box(
        Modifier
            .size(88.dp)
            .background(MaterialTheme.colorScheme.primaryContainer, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onPrimaryContainer, modifier = Modifier.size(44.dp))
    }
}

@Composable
internal fun Welcome(vm: DernViewModel) {
    Form {
        Spacer(Modifier.height(32.dp))
        LogoBadge(Icons.Filled.Key)
        Text("Dern", style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.Bold)
        Text(
            "Post-quantum, end-to-end encrypted secrets on your atproto account. " +
                "This phone joins an account that already uses Dern.",
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(16.dp))
        Button(onClick = { vm.startSetup(recover = false) }, modifier = Modifier.fillMaxWidth().height(52.dp)) {
            Text("Pair with another device")
        }
        Text(
            "Sign in, then scan the code a device that is already set up shows " +
                "(`dern device add` on a computer), or show one for it to scan.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedButton(onClick = { vm.startSetup(recover = true) }, modifier = Modifier.fillMaxWidth().height(52.dp)) {
            Text("Use the recovery kit")
        }
        Text(
            "Type the recovery kit in instead, when no other device is to hand.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
internal fun Locked(vm: DernViewModel) {
    val keys = vm.unlockMethod == UnlockMethod.DEVICE_KEY
    // Ask straight away; the button is for after a cancelled prompt.
    if (keys) LaunchedEffect(Unit) { vm.unlockWithKeys() }
    var passphrase by remember { mutableStateOf("") }
    val submit = { if (passphrase.isNotEmpty()) vm.unlock(passphrase) }
    Column(
        Modifier
            .fillMaxSize()
            .padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
    ) {
        LogoBadge(Icons.Filled.Lock)
        Text("Dern is locked", style = MaterialTheme.typography.headlineSmall)
        vm.account?.let {
            Text(it.did, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (keys) {
            Button(
                enabled = !vm.busy,
                onClick = vm::unlockWithKeys,
                modifier = Modifier.fillMaxWidth().height(52.dp),
            ) {
                Icon(Icons.Filled.Fingerprint, contentDescription = null)
                Spacer(Modifier.width(8.dp))
                Text("Unlock")
            }
        } else {
            SecretField(passphrase, { passphrase = it }, "Passphrase", onDone = submit)
            Button(
                enabled = passphrase.isNotEmpty() && !vm.busy,
                onClick = submit,
                modifier = Modifier.fillMaxWidth().height(52.dp),
            ) { Text("Unlock") }
        }
    }
}

/** A rounded search field, as at the top of most lists. */
@Composable
internal fun SearchField(query: String, onQuery: (String) -> Unit, placeholder: String, modifier: Modifier = Modifier) {
    OutlinedTextField(
        value = query,
        onValueChange = onQuery,
        placeholder = { Text(placeholder) },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        trailingIcon = {
            if (query.isNotEmpty()) {
                IconButton(onClick = { onQuery("") }) { Icon(Icons.Filled.Close, contentDescription = "Clear") }
            }
        },
        singleLine = true,
        shape = CircleShape,
        colors = OutlinedTextFieldDefaults.colors(
            focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
            focusedBorderColor = MaterialTheme.colorScheme.primary,
            unfocusedBorderColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        ),
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

/** Home: search across every vault, then the vaults themselves. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Vaults(vm: DernViewModel) {
    var query by rememberSaveable { mutableStateOf("") }
    val q = query.trim().lowercase()
    if (q.isNotEmpty()) LaunchedEffect(Unit) { vm.loadLogins() }
    PullToRefreshBox(isRefreshing = vm.busy || vm.syncing, onRefresh = vm::refreshVaults, modifier = Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { SearchField(query, { query = it }, "Search all logins") }
            if (vm.sessionExpired) {
                item {
                    Card(
                        colors = CardDefaults.cardColors(
                            containerColor = MaterialTheme.colorScheme.errorContainer,
                            contentColor = MaterialTheme.colorScheme.onErrorContainer,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 8.dp),
                    ) {
                        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text("Sign-in session expired", fontWeight = FontWeight.SemiBold)
                            Text(
                                "Cached vaults still open offline, but syncing requires signing in again.",
                                style = MaterialTheme.typography.bodySmall,
                            )
                            Button(enabled = !vm.busy, onClick = vm::reauthorize) {
                                Text("Sign in again")
                            }
                        }
                    }
                }
            }
            if (q.isNotEmpty()) {
                val found = vm.logins?.filter { e ->
                    listOfNotNull(e.name, e.username, e.url, e.vaultName).any { it.lowercase().contains(q) }
                }
                when {
                    found == null -> item {
                        Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                    }
                    found.isEmpty() -> item { EmptyNote("No logins match.") }
                    else -> items(found, key = { it.vault + "\n" + it.name }) { e ->
                        Box(Modifier.padding(horizontal = 8.dp)) {
                            ListRow(
                                title = e.name,
                                subtitle = listOfNotNull(e.username, e.vaultName).joinToString(" · "),
                                leading = { ItemAvatar(e.name) },
                                onClick = { vm.openLogin(e) },
                            )
                        }
                    }
                }
                return@LazyColumn
            }
            if (vm.vaults.isEmpty()) {
                item { EmptyNote(if (vm.busy) "Opening vaults…" else "No vaults yet. Create one with +.") }
            }
            item { SectionHeader("Vaults", Modifier.padding(horizontal = 24.dp)) }
            items(vm.vaults, key = { it.reference }) { vault -> VaultCard(vault) { vm.openVault(vault) } }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun VaultCard(vault: VaultSummary, onClick: () -> Unit) {
    val shared = vault.role.isNotEmpty() && vault.role != "owner"
    Card(
        onClick = onClick,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
    ) {
        Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .size(44.dp)
                    .background(MaterialTheme.colorScheme.secondaryContainer, MaterialTheme.shapes.medium),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    if (shared) Icons.Filled.Groups else Icons.Filled.Folder,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(vault.name, style = MaterialTheme.typography.titleMedium)
                val count = if (vault.itemCount == 1u) "1 item" else "${vault.itemCount} items"
                Text(
                    listOfNotNull(count, vault.role.takeIf { shared }).joinToString(" · "),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (vault.warnings.isNotEmpty()) {
                Icon(Icons.Filled.Warning, contentDescription = "Warnings", tint = MaterialTheme.colorScheme.error)
            }
        }
    }
}

@Composable
private fun EmptyNote(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
        modifier = Modifier
            .fillMaxWidth()
            .padding(32.dp),
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Items(vm: DernViewModel, vault: VaultSummary) {
    var query by rememberSaveable(vault.reference) { mutableStateOf("") }
    val q = query.trim().lowercase()
    val list = if (q.isEmpty()) {
        vm.items
    } else {
        vm.items.filter { it.name.lowercase().contains(q) || it.kind.lowercase().contains(q) }
    }
    PullToRefreshBox(isRefreshing = vm.busy, onRefresh = { vm.refreshItems(vault) }, modifier = Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { SearchField(query, { query = it }, "Search ${vault.name}") }
            if (vault.warnings.isNotEmpty()) {
                item {
                    WarningCard("This vault has warnings", vault.warnings)
                }
            }
            if (list.isEmpty() && !vm.busy) {
                item { EmptyNote(if (q.isEmpty()) "No items yet. Add one with +." else "Nothing matches.") }
            }
            items(list, key = { it.name }) { entry ->
                Box(Modifier.padding(horizontal = 8.dp)) { ItemRow(entry) { vm.openItem(vault, entry.name) } }
            }
        }
    }
}

@Composable
private fun WarningCard(title: String, lines: List<String>) {
    Card(
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        ),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Row(Modifier.padding(16.dp)) {
            Icon(Icons.Filled.Warning, contentDescription = null)
            Spacer(Modifier.width(12.dp))
            Column {
                Text(title, fontWeight = FontWeight.SemiBold)
                lines.forEach { Text(it, style = MaterialTheme.typography.bodySmall) }
            }
        }
    }
}

@Composable
private fun ItemRow(item: ItemSummary, onClick: () -> Unit) {
    ListRow(
        title = item.name,
        subtitle = kindLabel(item.kind),
        leading = { ItemAvatar(item.name) },
        trailing = {
            if (item.needsRotation) {
                Icon(Icons.Filled.Warning, contentDescription = "Needs rotation", tint = MaterialTheme.colorScheme.error)
            }
        },
        onClick = onClick,
    )
}

/** Fields shown in the clear. Everything else is masked until asked, since a type may hold any secret. */
private val PLAIN_KEYS = setOf("username", "email", "user", "url", "website", "host", "hostname", "port", "database", "name")

@Composable
internal fun ItemScreen(vault: VaultSummary, item: ItemDetail?) {
    if (item == null) {
        Centered { CircularProgressIndicator() }
        return
    }
    Form {
        Row(verticalAlignment = Alignment.CenterVertically) {
            ItemAvatar(item.name, size = 56.dp)
            Spacer(Modifier.width(16.dp))
            Column {
                Text(item.name, style = MaterialTheme.typography.headlineSmall)
                Text(
                    "${kindLabel(item.kind)} · ${vault.name} · v${item.version}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (item.needsRotation) {
            Card(
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.errorContainer,
                    contentColor = MaterialTheme.colorScheme.onErrorContainer,
                ),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(Modifier.padding(16.dp)) {
                    Icon(Icons.Filled.Warning, contentDescription = null)
                    Spacer(Modifier.width(12.dp))
                    Text("Someone who could read this item lost access. Change it where it is used.")
                }
            }
        }
        if (item.fields.isNotEmpty()) {
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column {
                    item.fields.forEachIndexed { i, field ->
                        if (i > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                            if (field.key == "totp") {
                                TotpRow(field.value) { context, code -> copy(context, "One-time code", code, sensitive = true) }
                            } else {
                                FieldRow(field.key, field.value)
                            }
                        }
                    }
                }
            }
        }
        item.notes?.takeIf { it.isNotBlank() }?.let { notes ->
            SectionHeader("Notes")
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                SelectionContainer { Text(notes, modifier = Modifier.padding(16.dp)) }
            }
        }
    }
}

@Composable
private fun FieldRow(key: String, value: String) {
    val context = LocalContext.current
    val secret = key.lowercase() !in PLAIN_KEYS
    var shown by remember(key) { mutableStateOf(!secret) }
    var confirmHttp by remember(value) { mutableStateOf(false) }
    val parsedUri = remember(value) { runCatching { Uri.parse(value.trim()) }.getOrNull() }
    val scheme = parsedUri?.scheme?.lowercase()
    val link = key.lowercase() in setOf("url", "website") &&
        scheme in setOf("https", "http") &&
        !parsedUri?.host.isNullOrBlank()
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .clickable { copy(context, key, value, sensitive = secret) },
    ) {
        Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
            Text(key, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
            Text(
                if (shown) value else "•".repeat(value.length.coerceIn(8, 16)),
                fontFamily = if (secret) FontFamily.Monospace else FontFamily.Default,
                style = MaterialTheme.typography.bodyLarge,
            )
        }
        if (secret) {
            IconButton(onClick = { shown = !shown }) {
                Icon(
                    if (shown) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                    contentDescription = if (shown) "Hide" else "Show",
                )
            }
        }
        if (link) {
            IconButton(onClick = {
                if (scheme == "http") {
                    confirmHttp = true
                } else {
                    openUrl(context, value.trim())
                }
            }) {
                Icon(Icons.AutoMirrored.Filled.OpenInNew, contentDescription = "Open")
            }
        }
        IconButton(onClick = { copy(context, key, value, sensitive = secret) }) {
            Icon(Icons.Filled.ContentCopy, contentDescription = "Copy $key")
        }
    }
    if (confirmHttp) {
        AlertDialog(
            onDismissRequest = { confirmHttp = false },
            title = { Text("Open unencrypted HTTP link?") },
            text = {
                Text("${value.trim()} uses http:// instead of https://. Traffic on this link is not encrypted.")
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmHttp = false
                    openUrl(context, value.trim())
                }) { Text("Open anyway") }
            },
            dismissButton = {
                TextButton(onClick = { confirmHttp = false }) { Text("Cancel") }
            },
        )
    }
}

private fun openUrl(context: Context, url: String) {
    val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
    val scheme = uri.scheme?.lowercase()
    if (scheme !in setOf("https", "http") || uri.host.isNullOrBlank()) return
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, uri))
    } catch (e: android.content.ActivityNotFoundException) {
        // Nothing can open it: copying still works.
    }
}

package academy.rawkode.dern.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.RestoreFromTrash
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.Unarchive
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import academy.rawkode.dern.ItemListFilter
import academy.rawkode.dern.core.AttachmentSummary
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
    var showResetDialog by remember { mutableStateOf(false) }

    LaunchedEffect(vm.pdsResetBanner) {
        if (vm.pdsResetBanner != null) showResetDialog = false
    }

    Form {
        vm.pdsResetBanner?.let { banner ->
            PdsResetConfirmationBanner(banner, onDismiss = vm::dismissPdsResetBanner)
        }
        Spacer(Modifier.height(16.dp))
        LogoBadge(Icons.Filled.Key)
        Text("Dern", style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.Bold)
        Text(
            "Post-quantum, end-to-end encrypted secrets, passkeys, and identities on your atproto account.",
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(8.dp))
        Button(onClick = vm::startCreateAccount, modifier = Modifier.fillMaxWidth().height(52.dp)) {
            Text("Create a new Dern account")
        }
        Text(
            "Set up a brand-new account using 2SKD (Master Password + Secret Key) and generate an Emergency Kit PDF.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedButton(onClick = { vm.startSetup(recover = false) }, modifier = Modifier.fillMaxWidth().height(52.dp)) {
            Text("Pair with another device")
        }
        Text(
            "Sign in, then scan the code an already enrolled device shows (`dern device add`).",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedButton(onClick = { vm.startSetup(recover = true) }, modifier = Modifier.fillMaxWidth().height(52.dp)) {
            Text("Recover with Secret Key or Kit")
        }
        Text(
            "Use your Master Password + Secret Key or legacy recovery kit when no other device is to hand.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedButton(
            enabled = !vm.busy,
            colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
            onClick = {
                vm.dismissPdsResetBanner()
                showResetDialog = true
            },
            modifier = Modifier.fillMaxWidth().height(52.dp),
        ) {
            Icon(Icons.Filled.DeleteForever, contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Reset existing Dern data on PDS")
        }
        Text(
            "Already used Dern on your atproto account before? Sign in with OAuth to remove old PDS records and start fresh.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }

    if (showResetDialog) {
        ResetPdsDataDialog(
            vm = vm,
            initialHandle = "",
            returnToCreateAccount = false,
            onDismiss = { showResetDialog = false },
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

/** Home: search across every vault & item type, offline outbox banner, quick tools, and vaults. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun Vaults(vm: DernViewModel) {
    var query by rememberSaveable { mutableStateOf("") }
    val q = query.trim().lowercase()
    LaunchedEffect(q) {
        if (q.isNotEmpty()) {
            vm.searchAll(q)
            vm.loadLogins()
        } else {
            vm.searchAll("")
        }
    }
    PullToRefreshBox(isRefreshing = vm.busy || vm.syncing, onRefresh = vm::refreshVaults, modifier = Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { SearchField(query, { query = it }, "Search items, tags, URLs") }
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
            if (vm.pendingWrites.isNotEmpty()) {
                val hasConflicts = vm.pendingWrites.any { it.conflict != null }
                item {
                    Card(
                        colors = CardDefaults.cardColors(
                            containerColor = if (hasConflicts) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 6.dp),
                    ) {
                        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Icon(Icons.Filled.CloudOff, contentDescription = null)
                                Spacer(Modifier.width(8.dp))
                                Text(
                                    if (hasConflicts) "${vm.pendingWrites.size} offline write(s) with conflicts"
                                    else "${vm.pendingWrites.size} pending offline write(s)",
                                    fontWeight = FontWeight.SemiBold,
                                )
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(enabled = !vm.busy, onClick = vm::flushOutbox) { Text("Sync now") }
                                OutlinedButton(onClick = vm::openOutbox) { Text("Review") }
                            }
                        }
                    }
                }
            }
            if (q.isNotEmpty()) {
                val indexedHits = vm.searchHits
                if (indexedHits != null && indexedHits.isNotEmpty()) {
                    items(indexedHits, key = { it.vault + "\n" + it.itemId }) { hit ->
                        Box(Modifier.padding(horizontal = 8.dp)) {
                            ListRow(
                                title = hit.name,
                                subtitle = listOfNotNull(
                                    kindLabel(hit.kind),
                                    hit.tags.takeIf { it.isNotEmpty() }?.joinToString(", "),
                                ).joinToString(" · "),
                                leading = { ItemAvatar(hit.name) },
                                onClick = { vm.openSearchHit(hit) },
                            )
                        }
                    }
                    return@LazyColumn
                }
                val found = vm.logins?.filter { e ->
                    listOfNotNull(e.name, e.username, e.url, e.vaultName).any { it.lowercase().contains(q) }
                }
                when {
                    found == null -> item {
                        Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                    }
                    found.isEmpty() -> item { EmptyNote("No items match.") }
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
            item {
                val context = LocalContext.current
                var showGenerator by remember { mutableStateOf(false) }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    AssistChip(
                        onClick = vm::openWatchtower,
                        leadingIcon = { Icon(Icons.Filled.Key, contentDescription = null, modifier = Modifier.size(18.dp)) },
                        label = {
                            Text(
                                vm.watchtowerReport?.let { "Watchtower (${it.summary.overallScore})" } ?: "Watchtower",
                            )
                        },
                    )
                    AssistChip(
                        onClick = { showGenerator = true },
                        label = { Text("Generator") },
                    )
                    AssistChip(
                        onClick = vm::openTrashArchive,
                        leadingIcon = { Icon(Icons.Filled.DeleteOutline, contentDescription = null, modifier = Modifier.size(18.dp)) },
                        label = { Text("Trash & Archive") },
                    )
                    AssistChip(
                        onClick = vm::openOutbox,
                        leadingIcon = { Icon(Icons.Filled.CloudOff, contentDescription = null, modifier = Modifier.size(18.dp)) },
                        label = { Text(if (vm.pendingWrites.isEmpty()) "Outbox" else "Outbox (${vm.pendingWrites.size})") },
                    )
                }
                if (showGenerator) {
                    UnifiedGeneratorDialog(
                        vm = vm,
                        useButtonLabel = "Copy & Close",
                        onDismiss = { showGenerator = false },
                        onUse = { secret ->
                            copy(context, secret.kind, secret.value, sensitive = true)
                            showGenerator = false
                        },
                    )
                }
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

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun Items(vm: DernViewModel, vault: VaultSummary) {
    var query by rememberSaveable(vault.reference) { mutableStateOf("") }
    val q = query.trim().lowercase()
    val source = when (vm.itemListFilter) {
        ItemListFilter.ACTIVE -> vm.items
        ItemListFilter.FAVORITES -> vm.items.filter { it.favorite }
        ItemListFilter.ARCHIVED -> vm.archivedItems
        ItemListFilter.TRASH -> vm.trashedItems
    }
    val list = if (q.isEmpty()) {
        source
    } else {
        source.filter { item ->
            item.name.lowercase().contains(q) ||
                item.kind.lowercase().contains(q) ||
                item.tags.any { it.lowercase().contains(q) }
        }
    }
    PullToRefreshBox(isRefreshing = vm.busy, onRefresh = { vm.refreshItems(vault) }, modifier = Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            item { SearchField(query, { query = it }, "Search ${vault.name}") }
            item {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    FilterChip(
                        selected = vm.itemListFilter == ItemListFilter.ACTIVE,
                        onClick = { vm.setItemFilter(ItemListFilter.ACTIVE) },
                        label = { Text("Active (${vm.items.size})") },
                    )
                    FilterChip(
                        selected = vm.itemListFilter == ItemListFilter.FAVORITES,
                        onClick = { vm.setItemFilter(ItemListFilter.FAVORITES) },
                        label = { Text("Favourites (${vm.items.count { it.favorite }})") },
                    )
                    FilterChip(
                        selected = vm.itemListFilter == ItemListFilter.ARCHIVED,
                        onClick = { vm.setItemFilter(ItemListFilter.ARCHIVED) },
                        label = { Text("Archive (${vm.archivedItems.size})") },
                    )
                    FilterChip(
                        selected = vm.itemListFilter == ItemListFilter.TRASH,
                        onClick = { vm.setItemFilter(ItemListFilter.TRASH) },
                        label = { Text("Trash (${vm.trashedItems.size})") },
                    )
                }
            }
            if (vault.warnings.isNotEmpty()) {
                item {
                    WarningCard("This vault has warnings", vault.warnings)
                }
            }
            if (list.isEmpty() && !vm.busy) {
                item {
                    EmptyNote(
                        if (q.isNotEmpty()) "Nothing matches."
                        else when (vm.itemListFilter) {
                            ItemListFilter.ACTIVE -> "No items yet. Add one with +."
                            ItemListFilter.FAVORITES -> "No favourite items yet."
                            ItemListFilter.ARCHIVED -> "No archived items."
                            ItemListFilter.TRASH -> "Trash is empty."
                        },
                    )
                }
            }
            items(list, key = { it.itemId.ifEmpty { it.name } }) { entry ->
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
    val badges = buildList {
        add(kindLabel(item.kind))
        if (item.hasTotp) add("TOTP")
        if (item.hasPasskey) add("Passkey")
        if (item.tags.isNotEmpty()) add(item.tags.joinToString(", "))
    }.joinToString(" · ")
    ListRow(
        title = item.name,
        subtitle = badges,
        leading = { ItemAvatar(item.name) },
        trailing = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (item.favorite) {
                    Icon(Icons.Filled.Star, contentDescription = "Favourite", tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
                }
                if (item.needsRotation) {
                    Icon(Icons.Filled.Warning, contentDescription = "Needs rotation", tint = MaterialTheme.colorScheme.error)
                }
            }
        },
        onClick = onClick,
    )
}

/** Fields shown in the clear. Everything else is masked until asked, since a type may hold any secret. */
private val PLAIN_KEYS = setOf(
    "username", "email", "user", "url", "website", "host", "hostname", "port", "database", "name",
    "holder", "expiry", "rpid", "rpname", "firstname", "lastname", "middlename", "phone",
    "street", "city", "region", "postalcode", "country", "company", "jobtitle",
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ItemScreen(vm: DernViewModel, vault: VaultSummary, item: ItemDetail?) {
    if (item == null) {
        Centered { CircularProgressIndicator() }
        return
    }
    val context = LocalContext.current
    val canWrite = vault.role == "owner" || vault.role == "writer"
    var previewAttachment by remember { mutableStateOf<Pair<AttachmentSummary, ByteArray>?>(null) }
    var confirmPurge by remember { mutableStateOf(false) }

    val attachLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        runCatching {
            val resolver = context.contentResolver
            val mime = resolver.getType(uri) ?: "application/octet-stream"
            var filename = "attachment"
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) filename = c.getString(0) ?: filename
            }
            val bytes = resolver.openInputStream(uri)?.use { it.readBytes() } ?: return@runCatching
            vm.uploadAttachment(vault, item.itemId.ifEmpty { item.name }, filename, mime, bytes)
        }
    }

    Form {
        Row(verticalAlignment = Alignment.CenterVertically) {
            ItemAvatar(item.name, size = 56.dp)
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(item.name, style = MaterialTheme.typography.headlineSmall)
                Text(
                    "${kindLabel(item.kind)} · ${vault.name} · v${item.version}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (canWrite && !item.trashed) {
                IconButton(onClick = { vm.toggleFavorite(vault, item) }) {
                    Icon(
                        if (item.favorite) Icons.Filled.Star else Icons.Filled.StarBorder,
                        contentDescription = if (item.favorite) "Unfavourite" else "Favourite",
                        tint = if (item.favorite) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }

        if (item.trashed) {
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("This item is in Trash", fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onErrorContainer)
                    if (canWrite) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = { vm.restoreTrashedItem(vault, item.itemId.ifEmpty { item.name }) }) {
                                Icon(Icons.Filled.RestoreFromTrash, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Restore")
                            }
                            OutlinedButton(onClick = { confirmPurge = true }) { Text("Delete forever") }
                        }
                    }
                }
            }
        } else if (item.archived) {
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Filled.Archive, contentDescription = null)
                    Spacer(Modifier.width(8.dp))
                    Text("Archived", modifier = Modifier.weight(1f))
                    if (canWrite) {
                        TextButton(onClick = { vm.toggleArchived(vault, item) }) { Text("Unarchive") }
                    }
                }
            }
        }

        if (item.tags.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                item.tags.forEach { tag ->
                    AssistChip(onClick = {}, label = { Text(tag) })
                }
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
                                TotpRow(field.value) { ctx, code -> copy(ctx, "One-time code", code, sensitive = true) }
                            } else {
                                FieldRow(field.key, field.value)
                            }
                        }
                    }
                }
            }
        }

        if (item.urls.isNotEmpty()) {
            SectionHeader("Websites & Apps")
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column {
                    item.urls.forEachIndexed { i, binding ->
                        if (i > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                            FieldRow(
                                key = listOfNotNull(binding.label, binding.mode).joinToString(" · "),
                                value = binding.url,
                                forceLink = true,
                                forceSecret = false,
                            )
                        }
                    }
                }
            }
        }

        item.sections.forEach { sec ->
            SectionHeader(sec.title)
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column {
                    sec.fields.forEachIndexed { i, cf ->
                        if (i > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                            if (cf.kind == "totp") {
                                TotpRow(cf.value) { ctx, code -> copy(ctx, cf.label, code, sensitive = true) }
                            } else {
                                FieldRow(
                                    key = cf.label,
                                    value = cf.value,
                                    forceLink = cf.kind == "url",
                                    forceSecret = cf.kind == "concealed",
                                )
                            }
                        }
                    }
                }
            }
        }

        SectionHeader("Attachments")
        if (item.attachments.isNotEmpty()) {
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column {
                    item.attachments.forEachIndexed { i, att ->
                        if (i > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    vm.downloadAttachment(vault, item.itemId.ifEmpty { item.name }, att.blobId) { bytes ->
                                        previewAttachment = att to bytes
                                    }
                                }
                                .padding(horizontal = 16.dp, vertical = 10.dp),
                        ) {
                            Icon(Icons.Filled.AttachFile, contentDescription = null)
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(att.filename, style = MaterialTheme.typography.bodyLarge)
                                Text("${att.mimeType} · ${att.sizeBytes} B", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            if (canWrite && !item.trashed) {
                                IconButton(onClick = { vm.deleteAttachment(vault, item.itemId.ifEmpty { item.name }, att.blobId) }) {
                                    Icon(Icons.Filled.Delete, contentDescription = "Remove attachment")
                                }
                            }
                        }
                    }
                }
            }
        }
        if (canWrite && !item.trashed) {
            OutlinedButton(onClick = { attachLauncher.launch(arrayOf("*/*")) }) {
                Icon(Icons.Filled.AttachFile, contentDescription = null)
                Spacer(Modifier.width(8.dp))
                Text("Attach encrypted file")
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

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { vm.openItemHistory(vault, item.name) }) {
                Icon(Icons.Filled.History, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Version history")
            }
            if (canWrite && !item.trashed) {
                OutlinedButton(onClick = { vm.toggleArchived(vault, item) }) {
                    Icon(
                        if (item.archived) Icons.Filled.Unarchive else Icons.Filled.Archive,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(if (item.archived) "Unarchive" else "Archive")
                }
            }
        }
    }

    previewAttachment?.let { (att, bytes) ->
        AttachmentPreviewDialog(att, bytes) { previewAttachment = null }
    }

    if (confirmPurge) {
        AlertDialog(
            onDismissRequest = { confirmPurge = false },
            title = { Text("Delete ${item.name} forever?") },
            text = { Text("This purges the item into an irreversible tombstone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmPurge = false
                    vm.purgeTrashedItem(vault, item.itemId.ifEmpty { item.name })
                }) { Text("Delete forever") }
            },
            dismissButton = { TextButton(onClick = { confirmPurge = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun FieldRow(
    key: String,
    value: String,
    forceLink: Boolean = false,
    forceSecret: Boolean? = null,
) {
    val context = LocalContext.current
    val secret = forceSecret ?: (key.lowercase() !in PLAIN_KEYS)
    var shown by remember(key, value) { mutableStateOf(!secret) }
    var confirmHttp by remember(value) { mutableStateOf(false) }
    val parsedUri = remember(value) { runCatching { Uri.parse(value.trim()) }.getOrNull() }
    val scheme = parsedUri?.scheme?.lowercase()
    val link = (forceLink || key.lowercase() in setOf("url", "website")) &&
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

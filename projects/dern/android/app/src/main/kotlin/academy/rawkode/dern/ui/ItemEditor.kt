package academy.rawkode.dern.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Casino
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.core.VaultSummary

/** One row of the editor: a field of the type, or one the user added. */
private class EditableField(val key: String, value: String, val spec: FieldSpec?) {
    var value by mutableStateOf(value)
    var keyText by mutableStateOf(key)
}

private class EditableUrl(url: String = "", mode: String = "domain", label: String = "") {
    var url by mutableStateOf(url)
    var mode by mutableStateOf(mode)
    var label by mutableStateOf(label)
}

private class EditableCustomField(label: String = "", value: String = "", kind: String = "text") {
    var label by mutableStateOf(label)
    var value by mutableStateOf(value)
    var kind by mutableStateOf(kind)
}

private class EditableSection(title: String = "", initialFields: List<EditableCustomField> = emptyList()) {
    var title by mutableStateOf(title)
    val fields = mutableStateListOf<EditableCustomField>().apply { addAll(initialFields) }
}

/** Field names that hold secrets in types the app knows nothing about. */
private val SECRET_KEYS = Regex("(?i)pass|secret|token|key|pin|cvc|totp|otp")
private val URL_MODES = listOf("domain", "host", "exact", "startsWith", "never")
private val CUSTOM_KINDS = listOf("text", "concealed", "totp", "url", "email", "date", "monthYear", "phone", "address", "reference")

/** Creates an item in [vault], or edits [name] when it is not null. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ItemEditor(vm: DernViewModel, vault: VaultSummary, name: String?) {
    val existing = vm.item?.takeIf { name != null }
    val types = vm.itemTypes
    if (types.isEmpty() || (name != null && existing == null)) {
        Column(
            Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) { CircularProgressIndicator() }
        return
    }
    var itemName by remember(name) { mutableStateOf(name ?: "") }
    var kind by remember(name) { mutableStateOf(existing?.kind ?: types.first().kind) }
    var notes by remember(name) { mutableStateOf(existing?.notes ?: "") }
    var favorite by remember(name) { mutableStateOf(existing?.favorite ?: false) }
    val archived = existing?.archived ?: false
    var newTag by remember(name) { mutableStateOf("") }
    val tags = remember(name) {
        mutableStateListOf<String>().apply { existing?.tags?.let(::addAll) }
    }
    val urls = remember(name) {
        mutableStateListOf<EditableUrl>().apply {
            existing?.urls?.forEach { add(EditableUrl(it.url, it.mode, it.label.orEmpty())) }
        }
    }
    val sections = remember(name) {
        mutableStateListOf<EditableSection>().apply {
            existing?.sections?.forEach { sec ->
                add(
                    EditableSection(
                        sec.title,
                        sec.fields.map { EditableCustomField(it.label, it.value, it.kind) },
                    ),
                )
            }
        }
    }
    val fields = remember(name) { mutableStateListOf<EditableField>() }
    val type = types.find { it.kind == kind }
    var totpScanError by remember { mutableStateOf<String?>(null) }

    // Lay the type's fields out first, keeping whatever was typed (or stored)
    // under the same names, then any other stored or added fields.
    LaunchedEffect(kind, types) {
        val typed = fields.associate { it.keyText to it.value }.toMutableMap()
        if (fields.isEmpty() && existing != null) {
            existing.fields.filter { !it.derived }.forEach { typed[it.key] = it.value }
        }
        val specs = type?.fields.orEmpty()
        val next = specs.map { EditableField(it.key, typed.remove(it.key) ?: "", it) } +
            typed.map { (k, v) -> EditableField(k, v, null) }
        fields.clear()
        fields.addAll(next)
    }

    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        OutlinedTextField(
            value = itemName,
            onValueChange = { itemName = it },
            label = { Text("Name") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        TypePicker(types, kind) { kind = it }
        type?.description?.let { Text(it, style = MaterialTheme.typography.bodySmall) }

        totpScanError?.let {
            Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
        }

        val domainHint = fields.firstOrNull {
            (it.spec?.key ?: it.keyText).lowercase() in setOf("url", "website")
        }?.value?.takeIf { it.isNotBlank() }

        fields.forEach { field ->
            val remove: (() -> Unit)? = if (field.spec == null) {
                { fields.remove(field) }
            } else {
                null
            }
            FieldEditor(
                vm = vm,
                domainHint = domainHint,
                field = field,
                onTotpError = { totpScanError = it },
                onRemove = remove,
            )
        }
        if (type == null || type.open) {
            OutlinedButton(onClick = { fields.add(EditableField("", "", null)) }) {
                Icon(Icons.Filled.Add, contentDescription = null)
                Text("Add field")
            }
        }

        HorizontalDivider()
        SectionHeader("Tags & Flags")
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Text("Favourite", modifier = Modifier.weight(1f))
            Switch(checked = favorite, onCheckedChange = { favorite = it })
        }
        if (tags.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                tags.forEach { tag ->
                    InputChip(
                        selected = true,
                        onClick = { tags.remove(tag) },
                        label = { Text(tag) },
                        trailingIcon = { Icon(Icons.Filled.Close, contentDescription = "Remove $tag", modifier = Modifier.size(16.dp)) },
                    )
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                value = newTag,
                onValueChange = { newTag = it },
                label = { Text("Add tag") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            OutlinedButton(
                enabled = newTag.isNotBlank(),
                onClick = {
                    val clean = newTag.trim()
                    if (clean.isNotEmpty() && clean !in tags) tags.add(clean)
                    newTag = ""
                },
            ) { Text("Add") }
        }

        HorizontalDivider()
        SectionHeader("Additional URLs & Match Modes")
        urls.forEachIndexed { idx, entry ->
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("URL #${idx + 1}", style = MaterialTheme.typography.labelMedium, modifier = Modifier.weight(1f))
                        IconButton(onClick = { urls.remove(entry) }) {
                            Icon(Icons.Filled.Close, contentDescription = "Remove URL")
                        }
                    }
                    OutlinedTextField(
                        value = entry.url,
                        onValueChange = { entry.url = it },
                        label = { Text("URL or androidapp://") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        DropdownSelector(
                            label = "Match",
                            selected = entry.mode,
                            options = URL_MODES,
                            onSelect = { entry.mode = it },
                        )
                        OutlinedTextField(
                            value = entry.label,
                            onValueChange = { entry.label = it },
                            label = { Text("Label (optional)") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
        OutlinedButton(onClick = { urls.add(EditableUrl()) }) {
            Icon(Icons.Filled.Add, contentDescription = null)
            Spacer(Modifier.size(6.dp))
            Text("Add URL binding")
        }

        HorizontalDivider()
        SectionHeader("Custom Sections")
        sections.forEach { sec ->
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        OutlinedTextField(
                            value = sec.title,
                            onValueChange = { sec.title = it },
                            label = { Text("Section title") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = { sections.remove(sec) }) {
                            Icon(Icons.Filled.Close, contentDescription = "Remove section")
                        }
                    }
                    sec.fields.forEach { cf ->
                        CustomSectionFieldEditor(
                            vm = vm,
                            domainHint = domainHint,
                            field = cf,
                            onTotpError = { totpScanError = it },
                            onRemove = { sec.fields.remove(cf) },
                        )
                    }
                    OutlinedButton(onClick = { sec.fields.add(EditableCustomField()) }) {
                        Icon(Icons.Filled.Add, contentDescription = null)
                        Spacer(Modifier.size(6.dp))
                        Text("Add custom field")
                    }
                }
            }
        }
        OutlinedButton(onClick = { sections.add(EditableSection("Extra", listOf(EditableCustomField()))) }) {
            Icon(Icons.Filled.Add, contentDescription = null)
            Spacer(Modifier.size(6.dp))
            Text("Add custom section")
        }

        HorizontalDivider()
        OutlinedTextField(
            value = notes,
            onValueChange = { notes = it },
            label = { Text("Notes") },
            minLines = 3,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedButton(onClick = { vm.back() }) { Text("Cancel") }
            Button(
                enabled = itemName.isNotBlank() && !vm.busy,
                onClick = {
                    vm.saveRichItem(
                        vault,
                        name,
                        RichItemInput(
                            name = itemName.trim(),
                            kind = kind,
                            fields = fields.map { ItemField(it.keyText.trim(), it.value, false) },
                            notes = notes.ifBlank { null },
                            tags = tags.toList(),
                            favorite = favorite,
                            archived = archived,
                            urls = urls.filter { it.url.isNotBlank() }.map {
                                UrlBindingEntry(
                                    url = it.url.trim(),
                                    mode = it.mode,
                                    label = it.label.trim().ifEmpty { null },
                                )
                            },
                            sections = sections.filter { it.title.isNotBlank() }.map { sec ->
                                CustomSectionEntry(
                                    title = sec.title.trim(),
                                    fields = sec.fields.filter { it.label.isNotBlank() && it.value.isNotEmpty() }.map {
                                        CustomFieldEntry(
                                            label = it.label.trim(),
                                            value = it.value,
                                            kind = it.kind,
                                        )
                                    },
                                )
                            },
                        ),
                    )
                },
            ) { Text("Save") }
        }
    }
}

@Composable
private fun DropdownSelector(
    label: String,
    selected: String,
    options: List<String>,
    onSelect: (String) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(end = 4.dp))
        TextButton(onClick = { open = true }) {
            Text(selected, fontFamily = FontFamily.Monospace)
            Icon(Icons.Filled.ArrowDropDown, contentDescription = label)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { opt ->
                DropdownMenuItem(
                    text = { Text(opt, fontFamily = FontFamily.Monospace) },
                    onClick = {
                        open = false
                        onSelect(opt)
                    },
                )
            }
        }
    }
}

@Composable
private fun CustomSectionFieldEditor(
    vm: DernViewModel,
    domainHint: String?,
    field: EditableCustomField,
    onTotpError: (String) -> Unit,
    onRemove: () -> Unit,
) {
    val isSecret = field.kind == "concealed" || field.kind == "totp"
    val isTotp = field.kind == "totp"
    var shown by remember(field) { mutableStateOf(false) }
    var generating by remember(field) { mutableStateOf(false) }
    val scanTotp = rememberTotpScanner(
        onSecret = {
            field.value = it
            shown = true
        },
        onError = onTotpError,
    )

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            OutlinedTextField(
                value = field.label,
                onValueChange = { field.label = it },
                label = { Text("Label") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            DropdownSelector("Kind", field.kind, CUSTOM_KINDS) { field.kind = it }
            IconButton(onClick = onRemove) { Icon(Icons.Filled.Close, contentDescription = "Remove custom field") }
        }
        OutlinedTextField(
            value = field.value,
            onValueChange = { field.value = it },
            label = { Text("Value") },
            singleLine = field.kind != "address",
            minLines = if (field.kind == "address") 2 else 1,
            visualTransformation = if (isSecret && !shown) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(
                keyboardType = if (isSecret) KeyboardType.Password else KeyboardType.Text,
                autoCorrectEnabled = false,
            ),
            trailingIcon = if (isSecret) {
                {
                    Row {
                        IconButton(onClick = { shown = !shown }) {
                            Icon(
                                if (shown) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                contentDescription = if (shown) "Hide" else "Show",
                            )
                        }
                        if (isTotp) {
                            IconButton(onClick = scanTotp) {
                                Icon(Icons.Filled.QrCodeScanner, contentDescription = "Scan TOTP QR")
                            }
                        } else {
                            IconButton(onClick = { generating = true }) {
                                Icon(Icons.Filled.Casino, contentDescription = "Generate")
                            }
                        }
                    }
                }
            } else {
                null
            },
            modifier = Modifier.fillMaxWidth(),
        )
    }
    if (generating) {
        UnifiedGeneratorDialog(
            vm = vm,
            initialDomain = domainHint,
            onDismiss = { generating = false },
            onUse = { secret ->
                field.value = secret.value
                shown = true
                generating = false
            },
        )
    }
}

@Composable
private fun TypePicker(types: List<ItemTypeInfo>, kind: String, onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text("Type", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(end = 12.dp))
        TextButton(onClick = { open = true }) {
            Text(kind, fontFamily = FontFamily.Monospace)
            Icon(Icons.Filled.ArrowDropDown, contentDescription = "Choose a type")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            types.forEach { t ->
                DropdownMenuItem(
                    text = { Text(t.kind, fontFamily = FontFamily.Monospace) },
                    onClick = {
                        open = false
                        onPick(t.kind)
                    },
                )
            }
        }
    }
}

@Composable
private fun FieldEditor(
    vm: DernViewModel,
    domainHint: String?,
    field: EditableField,
    onTotpError: (String) -> Unit,
    onRemove: (() -> Unit)?,
) {
    val spec = field.spec
    val keyLower = (spec?.key ?: field.keyText).lowercase()
    val isTotp = keyLower == "totp" || keyLower == "otp"
    val isPassword = keyLower == "password"
    val secret = spec?.secret ?: SECRET_KEYS.containsMatchIn(field.keyText)
    val hint = spec?.hint
    var shown by remember(field) { mutableStateOf(false) }
    var generating by remember(field) { mutableStateOf(false) }
    val scanTotp = rememberTotpScanner(
        onSecret = {
            field.value = it
            shown = true
        },
        onError = onTotpError,
    )
    val strength = remember(field.value, isPassword) {
        if (isPassword && field.value.isNotEmpty()) vm.measureSecretStrength(field.value) else null
    }

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (spec == null) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = field.keyText,
                    onValueChange = { field.keyText = it },
                    label = { Text("Field name") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                onRemove?.let {
                    IconButton(onClick = it) { Icon(Icons.Filled.Close, contentDescription = "Remove field") }
                }
            }
        }
        val label = when {
            spec == null -> "Value"
            spec.required -> spec.key
            else -> "${spec.key} (optional)"
        }
        OutlinedTextField(
            value = field.value,
            onValueChange = { field.value = it },
            label = { Text(label) },
            supportingText = if (strength != null) {
                { Text("Strength: ${strength.level.uppercase()} (${strength.effectiveBits.toInt()} effective bits)") }
            } else if (hint != null) {
                { Text(hint) }
            } else {
                null
            },
            singleLine = spec?.multiline != true,
            minLines = if (spec?.multiline == true) 4 else 1,
            visualTransformation = if (secret && !shown) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(
                keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text,
                autoCorrectEnabled = false,
            ),
            trailingIcon = if (secret) {
                {
                    Row {
                        IconButton(onClick = { shown = !shown }) {
                            Icon(
                                if (shown) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                contentDescription = if (shown) "Hide" else "Show",
                            )
                        }
                        if (isTotp) {
                            IconButton(onClick = scanTotp) {
                                Icon(Icons.Filled.QrCodeScanner, contentDescription = "Scan TOTP QR")
                            }
                        } else {
                            IconButton(onClick = { generating = true }) {
                                Icon(Icons.Filled.Casino, contentDescription = "Generate")
                            }
                        }
                    }
                }
            } else {
                null
            },
            modifier = Modifier.fillMaxWidth(),
        )
    }
    if (generating) {
        UnifiedGeneratorDialog(
            vm = vm,
            initialDomain = domainHint,
            onDismiss = { generating = false },
            onUse = { secretResult ->
                field.value = secretResult.value
                shown = true
                generating = false
            },
        )
    }
}

/** Asks before deleting [item]; [shared] when it lives in another vault through a link. */
@Composable
fun ConfirmDelete(item: ItemDetail, shared: Boolean, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Move ${item.name} to Trash?") },
        text = {
            Text(
                if (shared) {
                    "This removes the link only. The shared item stays where it is."
                } else {
                    "You can restore it from Trash later or permanently purge it."
                },
            )
        },
        confirmButton = { TextButton(onClick = onConfirm) { Text(if (shared) "Remove link" else "Move to Trash") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

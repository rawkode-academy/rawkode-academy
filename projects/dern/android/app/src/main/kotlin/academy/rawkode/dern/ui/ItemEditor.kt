package academy.rawkode.dern.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Casino
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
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
import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.VaultSummary

/** One row of the editor: a field of the type, or one the user added. */
private class EditableField(val key: String, value: String, val spec: FieldSpec?) {
    var value by mutableStateOf(value)
    var keyText by mutableStateOf(key)
}

/** Field names that hold secrets in types the app knows nothing about. */
private val SECRET_KEYS = Regex("(?i)pass|secret|token|key|pin|cvc|totp|otp")

/** Creates an item in [vault], or edits [name] when it is not null. */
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
    val fields = remember(name) { mutableStateListOf<EditableField>() }
    val type = types.find { it.kind == kind }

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

        fields.forEach { field ->
            val remove: (() -> Unit)? = if (field.spec == null) {
                { fields.remove(field) }
            } else {
                null
            }
            FieldEditor(field = field, generate = vm::generatePassword, onRemove = remove)
        }
        if (type == null || type.open) {
            OutlinedButton(onClick = { fields.add(EditableField("", "", null)) }) {
                Icon(Icons.Filled.Add, contentDescription = null)
                Text("Add field")
            }
        }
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
                    vm.saveItem(
                        vault,
                        name,
                        ItemInput(
                            name = itemName.trim(),
                            kind = kind,
                            fields = fields.map { ItemField(it.keyText.trim(), it.value, false) },
                            notes = notes.ifBlank { null },
                        ),
                    )
                },
            ) { Text("Save") }
        }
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
    field: EditableField,
    generate: (Int, Boolean) -> String,
    onRemove: (() -> Unit)?,
) {
    val spec = field.spec
    val secret = spec?.secret ?: SECRET_KEYS.containsMatchIn(field.keyText)
    val hint = spec?.hint
    var shown by remember(field) { mutableStateOf(false) }
    var generating by remember(field) { mutableStateOf(false) }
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
            supportingText = if (hint != null) {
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
                        IconButton(onClick = { generating = true }) {
                            Icon(Icons.Filled.Casino, contentDescription = "Generate")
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
        GenerateDialog(generate, onDismiss = { generating = false }) {
            field.value = it
            shown = true
            generating = false
        }
    }
}

@Composable
private fun GenerateDialog(
    generate: (Int, Boolean) -> String,
    onDismiss: () -> Unit,
    onUse: (String) -> Unit,
) {
    var length by remember { mutableStateOf(24f) }
    var symbols by remember { mutableStateOf(true) }
    var candidate by remember { mutableStateOf(generate(24, true)) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Generate a password") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(candidate, fontFamily = FontFamily.Monospace)
                Text("Length: ${length.toInt()}")
                Slider(
                    value = length,
                    onValueChange = { length = it },
                    onValueChangeFinished = { candidate = generate(length.toInt(), symbols) },
                    valueRange = 8f..64f,
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Symbols", modifier = Modifier.weight(1f))
                    Switch(checked = symbols, onCheckedChange = {
                        symbols = it
                        candidate = generate(length.toInt(), it)
                    })
                }
                TextButton(onClick = { candidate = generate(length.toInt(), symbols) }) { Text("Another") }
            }
        },
        confirmButton = { TextButton(onClick = { onUse(candidate) }) { Text("Use") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Asks before deleting [item]; [shared] when it lives in another vault through a link. */
@Composable
fun ConfirmDelete(item: ItemDetail, shared: Boolean, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Delete ${item.name}?") },
        text = {
            Text(
                if (shared) {
                    "This removes the link only. The shared item stays where it is."
                } else {
                    "It is deleted for everyone who can open this vault."
                },
            )
        },
        confirmButton = { TextButton(onClick = onConfirm) { Text("Delete") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoiceOutcome
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.ReceivedPasskeyStatus
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

/** Test tags of the screen for received passkeys. */
object ReceivedPasskeysTags {
    const val LIST = "received-passkeys-list"
    const val SAVE = "received-passkeys-save"
    const val FINISH = "received-passkeys-finish"
}

/** The choice that leaves a passkey out. */
const val DO_NOT_IMPORT_LABEL = "Don't import"

/** Sorting the passkeys another app sent into vaults, over [viewModel]; [onClose] leaves the screen. */
@Composable
fun ReceivedPasskeysScreen(
    viewModel: ReceivedPasskeysViewModel,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    when {
        state.loading && state.passkeys.isEmpty() ->
            Box(modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
        state.passkeys.isEmpty() -> NothingWaits(state, viewModel, onClose, modifier)
        else -> ReceivedPasskeysContent(state, viewModel, onClose, modifier)
    }
    if (state.confirmingForget) {
        ConfirmDialog(
            title = if (state.leftBehind == 1) "Leave 1 passkey out?" else "Leave ${state.leftBehind} passkeys out?",
            message = "They are not in Dern. Keep them in the other app. To bring them in later, start a new transfer.",
            confirmLabel = "Leave out",
            onConfirm = { viewModel.forget(onClose) },
            onDismissRequest = viewModel::cancelForget,
        )
    }
}

@Composable
private fun NothingWaits(
    state: ReceivedPasskeysUiState,
    actions: ReceivedPasskeysViewModel,
    onClose: () -> Unit,
    modifier: Modifier,
) {
    val error = state.error
    Column(modifier.fillMaxSize().padding(16.dp)) {
        when {
            error != null -> Callout(
                error,
                tone = CalloutTone.Danger,
                action = { TextButton(onClick = actions::load) { Text("Try again") } },
            )
            state.saved > 0 -> EmptyState(
                icon = DernIcons.Check,
                title = "${passkeys(state.saved)} saved",
                text = CHECK_FIRST_TEXT,
                action = { Button(onClick = onClose) { Text("Done") } },
            )
            else -> EmptyState(
                icon = DernIcons.Fingerprint,
                title = "No passkeys are waiting",
                text = "Dern keeps received passkeys for 10 minutes after it locks. The other app still has them, " +
                    "so you can transfer them again.",
                action = { Button(onClick = onClose) { Text("Close") } },
            )
        }
    }
}

@Composable
private fun ReceivedPasskeysContent(
    state: ReceivedPasskeysUiState,
    actions: ReceivedPasskeysViewModel,
    onClose: () -> Unit,
    modifier: Modifier,
) {
    Column(modifier.fillMaxSize()) {
        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth().testTag(ReceivedPasskeysTags.LIST),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 16.dp),
        ) {
            item { Introduction(state) }
            for ((index, group) in state.groups.withIndex()) {
                item(key = "group-$index") { GroupHeader(group, state, actions) }
                itemsIndexed(group.passkeys, key = { _, it -> it.id.toInt() }) { row, passkey ->
                    ChoosableRow(passkey, groupShape(row, group.passkeys.size), state, actions)
                }
            }
            plainRows("Already in Dern", state.stored) { it.storedIn?.let { vault -> "In $vault" } }
            plainRows("Dern can't import", state.unusable) { reason(it) }
        }
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (state.busy) CircularProgressIndicator(Modifier.padding(end = 8.dp))
            TextButton(
                onClick = { actions.finish(onClose) },
                enabled = !state.busy,
                modifier = Modifier.testTag(ReceivedPasskeysTags.FINISH),
            ) { Text("Finish") }
            if (state.groups.isNotEmpty()) {
                Button(
                    onClick = actions::save,
                    enabled = !state.busy && state.chosen > 0,
                    modifier = Modifier.testTag(ReceivedPasskeysTags.SAVE),
                ) { Text(if (state.chosen == 0) "Save" else "Save ${passkeys(state.chosen)}") }
            }
        }
    }
}

@Composable
private fun Introduction(state: ReceivedPasskeysUiState) {
    val waiting = state.groups.sumOf { it.passkeys.size }
    Column(Modifier.padding(bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (state.saved > 0) Callout("${passkeys(state.saved)} saved. $CHECK_FIRST_TEXT", icon = DernIcons.Check)
        state.error?.let { Callout(it, tone = CalloutTone.Danger) }
        if (state.problems.isNotEmpty()) {
            Callout(
                "${passkeys(state.problems.size)} could not be saved. They are still here, so you can try again.",
                tone = CalloutTone.Danger,
            )
        }
        if (waiting > 0) {
            Text(
                if (state.saved > 0) {
                    "${passkeys(waiting)} still waiting. Choose a vault for each one you want."
                } else {
                    "${passkeys(waiting)} arrived, and none is saved yet. Choose a vault for a whole group, " +
                        "or tap a passkey to send it somewhere else."
                },
            )
        }
        if (state.groups.isNotEmpty() && state.groups.all { it.name == null }) {
            Text("The other app didn't say which vaults they came from.")
        }
        val extended = state.groups.sumOf { group -> group.passkeys.count { it.hasExtensions } }
        if (extended > 0) {
            Callout(
                "${passkeys(extended)} can also unlock data on their site, not only sign in. Dern keeps what that " +
                    "needs but can't use it yet, so keep these in the other app too. They are marked below.",
            )
        }
    }
}

@Composable
private fun GroupHeader(group: ReceivedGroup, state: ReceivedPasskeysUiState, actions: ReceivedPasskeysViewModel) {
    val chosen = group.passkeys.map { state.choices[it.id] }.distinct()
    Column(Modifier.padding(top = 12.dp, bottom = 8.dp)) {
        val name = group.name ?: if (state.groups.size == 1) "All passkeys" else "No vault named"
        SectionHeader("$name (${group.passkeys.size})")
        ChoiceField(
            label = "Save in",
            selected = when {
                chosen.size > 1 -> "Several vaults"
                chosen.single() == null -> "Choose a vault"
                else -> state.vaultName(chosen.single())
            },
            choices = state.vaults + null,
            choiceLabel = { it?.name ?: DO_NOT_IMPORT_LABEL },
            enabled = !state.busy,
            onChoose = { actions.chooseForGroup(group, it?.reference) },
        )
    }
}

@Composable
private fun ChoosableRow(
    passkey: ReceivedPasskey,
    shape: Shape,
    state: ReceivedPasskeysUiState,
    actions: ReceivedPasskeysViewModel,
) {
    var expanded by remember { mutableStateOf(false) }
    val vault = state.choices[passkey.id]
    val target = if (vault == null) "Not imported" else "To ${state.vaultName(vault)}"
    val marks = listOfNotNull(
        passkey.userName.ifEmpty { null },
        target,
        "also unlocks data".takeIf { passkey.hasExtensions },
        state.problems[passkey.id]?.let { reason(it) },
    )
    Box {
        DernRow(
            title = passkey.rpId,
            subtitle = marks.joinToString(" · "),
            subtitleMaxLines = 4,
            shape = shape,
            enabled = !state.busy,
            onClick = { expanded = true },
            leading = { ItemIcon(title = passkey.rpId) },
        )
        DernDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            for (choice in state.vaults + null) {
                DropdownMenuItem(
                    text = { Text(choice?.name ?: DO_NOT_IMPORT_LABEL) },
                    onClick = {
                        expanded = false
                        actions.chooseForPasskey(passkey, choice?.reference)
                    },
                )
            }
        }
    }
}

/** Passkeys nothing can be chosen for, under [title], each with what [detail] says. */
private fun LazyListScope.plainRows(
    title: String,
    passkeys: List<ReceivedPasskey>,
    detail: (ReceivedPasskey) -> String?,
) {
    if (passkeys.isEmpty()) return
    item(key = title) { SectionHeader("$title (${passkeys.size})", Modifier.padding(top = 20.dp)) }
    itemsIndexed(passkeys, key = { _, it -> it.id.toInt() }) { row, passkey ->
        val name = passkey.rpId.ifEmpty { passkey.title }.ifEmpty { "Unknown site" }
        DernRow(
            title = name,
            subtitle = listOfNotNull(passkey.userName.ifEmpty { null }, detail(passkey)).joinToString(" · "),
            subtitleMaxLines = 4,
            shape = groupShape(row, passkeys.size),
            leading = { ItemIcon(title = name) },
        )
    }
}

private fun ReceivedPasskeysUiState.vaultName(reference: String?): String =
    vaults.firstOrNull { it.reference == reference }?.name ?: "Unknown vault"

private fun passkeys(count: Int): String = if (count == 1) "1 passkey" else "$count passkeys"

/** Why Dern can't take [passkey]. */
private fun reason(passkey: ReceivedPasskey): String = when (passkey.status) {
    ReceivedPasskeyStatus.CONFLICTING -> CONFLICT_TEXT
    ReceivedPasskeyStatus.BAD_WEBSITE -> "Its website is missing or not valid"
    ReceivedPasskeyStatus.BAD_KEY -> "Its key is damaged or of a kind Dern can't use"
    ReceivedPasskeyStatus.DAMAGED -> "Part of it is missing or damaged"
    ReceivedPasskeyStatus.NEW, ReceivedPasskeyStatus.STORED -> ""
}

/** Why the last save left a passkey out. */
private fun reason(outcome: PasskeyChoiceOutcome): String = when (outcome) {
    PasskeyChoiceOutcome.CONFLICTING -> CONFLICT_TEXT
    PasskeyChoiceOutcome.REFUSED -> "This vault's rules don't allow it"
    PasskeyChoiceOutcome.NOT_SAVED -> "The vault could not be reached"
    PasskeyChoiceOutcome.SAVED, PasskeyChoiceOutcome.ALREADY_STORED -> ""
}

private const val CONFLICT_TEXT = "Dern has a different passkey with the same identifier"

private const val CHECK_FIRST_TEXT =
    "Sign in to a few sites with Dern before you delete anything from the other app."

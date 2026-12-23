package academy.rawkode.dern.transfer

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.window.DernDropdownMenu
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

/** A scrolling screen of [content] sections. */
@Composable
internal fun TransferPage(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
        content = content,
    )
}

/** A titled panel with [content]. */
@Composable
internal fun TransferSection(
    title: String,
    modifier: Modifier = Modifier,
    description: String? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    DernGroup(modifier, title = title) {
        GroupPanel(contentPadding = PaddingValues(16.dp)) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (description != null) {
                    Text(
                        description,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                content()
            }
        }
    }
}

/** A message: an error, a warning or a result. */
@Composable
internal fun TransferNotice(
    text: String,
    modifier: Modifier = Modifier,
    tone: NoticeTone = NoticeTone.Information,
    onDismiss: (() -> Unit)? = null,
) {
    Callout(
        text,
        modifier,
        tone = if (tone == NoticeTone.Error) CalloutTone.Danger else CalloutTone.Neutral,
        icon = when (tone) {
            NoticeTone.Error -> DernIcons.Error
            NoticeTone.Warning -> DernIcons.Warning
            NoticeTone.Information -> DernIcons.Info
        },
        action = onDismiss?.let { dismiss -> { TextButton(onClick = dismiss) { Text("Dismiss") } } },
    )
}

/** What a [TransferNotice] is about. */
internal enum class NoticeTone { Error, Warning, Information }

/**
 * A choice from a list: a button showing [selected] that opens a protected
 * menu of [options].
 */
@Composable
internal fun <T> ChoiceSelector(
    label: String,
    selected: T,
    options: List<T>,
    optionLabel: (T) -> String,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    var expanded by remember { mutableStateOf(false) }
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge)
        Box {
            OutlinedButton(
                onClick = { expanded = true },
                enabled = enabled,
                modifier = Modifier
                    .fillMaxWidth()
                    .semantics { contentDescription = "$label: ${optionLabel(selected)}" },
            ) {
                Text(optionLabel(selected), modifier = Modifier.weight(1f))
                Icon(DernIcons.ExpandMore, contentDescription = null)
            }
            DernDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                for (option in options) {
                    DropdownMenuItem(
                        text = { Text(optionLabel(option)) },
                        onClick = {
                            expanded = false
                            onSelect(option)
                        },
                        modifier = Modifier.testTag("$label option ${optionLabel(option)}"),
                    )
                }
            }
        }
    }
}

/** The re-authentication dialog an export waits on, if any. */
@Composable
internal fun TransferPromptDialog(
    prompt: TransferPrompt?,
    onConfirm: (SecretInput?) -> Unit,
    onDismiss: () -> Unit,
) {
    when (prompt) {
        null -> Unit
        is TransferPrompt.Reauthenticate -> ReauthenticationDialog(
            title = prompt.scope.title,
            message = "Confirm it is you to continue.",
            passphraseRequired = prompt.passphraseRequired,
            onConfirm = onConfirm,
            onDismissRequest = onDismiss,
        )
    }
}

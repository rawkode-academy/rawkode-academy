package academy.rawkode.dern.ui.reauthentication

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.window.DernAlertDialog
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp

/** The label of the passphrase field in [ReauthenticationDialog]. */
const val REAUTHENTICATION_PASSPHRASE_LABEL = "Current passphrase"

/** What a device-key user is told before the system prompt. */
const val DEVICE_PROMPT_TEXT = "Dern will ask for your fingerprint, face or screen lock."

/**
 * Asks the user to prove who they are before [title]'s operation. A
 * passphrase keyring ([passphraseRequired]) gets a secret field; a device-key
 * keyring gets no text field at all, only "Continue", after which the
 * caller shows the system prompt.
 *
 * [onConfirm] receives the typed passphrase as a [SecretInput] the caller
 * must use or wipe (`ProtectionProvider.withReauthentication` does both), or
 * `null` for a device key. The field is emptied as soon as its value is
 * read. The dialog closes itself, emptying the field, when Dern locks while
 * it is open.
 */
@Composable
fun ReauthenticationDialog(
    title: String,
    message: String,
    passphraseRequired: Boolean,
    onConfirm: (passphrase: SecretInput?) -> Unit,
    onDismissRequest: () -> Unit,
    confirmLabel: String = "Continue",
    errorMessage: String? = null,
    busy: Boolean = false,
) {
    val field = rememberSecretFieldState()
    DismissOnLock {
        field.clear()
        onDismissRequest()
    }
    val canConfirm = !busy && (!passphraseRequired || !field.isEmpty)
    DernAlertDialog(
        onDismissRequest = {
            field.clear()
            onDismissRequest()
        },
        dismissOnClickOutside = false,
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text(message)
                if (passphraseRequired) {
                    SecretTextField(
                        state = field,
                        label = REAUTHENTICATION_PASSPHRASE_LABEL,
                        enabled = !busy,
                        isError = errorMessage != null,
                        supportingText = errorMessage,
                    )
                } else {
                    Text(DEVICE_PROMPT_TEXT, style = MaterialTheme.typography.bodySmall)
                    if (errorMessage != null) {
                        Text(errorMessage, color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = canConfirm,
                onClick = {
                    if (passphraseRequired) {
                        val passphrase = field.read()
                        field.clear()
                        onConfirm(passphrase)
                    } else {
                        onConfirm(null)
                    }
                },
            ) { Text(confirmLabel) }
        },
        dismissButton = {
            TextButton(
                onClick = {
                    field.clear()
                    onDismissRequest()
                },
            ) { Text("Cancel") }
        },
    )
}

/** The label of the box in [RiskAcknowledgementDialog]. */
const val RISK_ACKNOWLEDGEMENT_LABEL = "I understand the risks"

/**
 * Spells out what an export exposes ([consequences], in plain words) and
 * asks the user to tick a box that starts unticked. [onConfirm] receives
 * `acknowledgedRisk`, which is the box's state and so true only when the
 * user ticked it; Continue stays disabled until then. Rust checks the flag
 * again. The box is never saved, and a lock closes the dialog.
 */
@Composable
fun RiskAcknowledgementDialog(
    title: String,
    consequences: List<String>,
    onConfirm: (acknowledgedRisk: Boolean) -> Unit,
    onDismissRequest: () -> Unit,
    confirmLabel: String = "Continue",
) {
    var acknowledged by remember { mutableStateOf(false) }
    DismissOnLock {
        acknowledged = false
        onDismissRequest()
    }
    DernAlertDialog(
        onDismissRequest = onDismissRequest,
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                for (consequence in consequences) {
                    Text(consequence)
                }
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .toggleable(
                            value = acknowledged,
                            role = Role.Checkbox,
                            onValueChange = { acknowledged = it },
                        )
                        .padding(vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // The row handles the toggle, so the box has no click of its own.
                    Checkbox(checked = acknowledged, onCheckedChange = null)
                    Text(RISK_ACKNOWLEDGEMENT_LABEL, modifier = Modifier.padding(start = 12.dp))
                }
            }
        },
        confirmButton = {
            TextButton(enabled = acknowledged, onClick = { onConfirm(acknowledged) }) { Text(confirmLabel) }
        },
        dismissButton = { TextButton(onClick = onDismissRequest) { Text("Cancel") } },
    )
}

/**
 * Runs [onLocked] once when the lock epoch moves past the one this dialog
 * opened under: a dialog that asks for a secret never outlives a lock,
 * even before the screen that opened it leaves the composition.
 */
@Composable
private fun DismissOnLock(onLocked: () -> Unit) {
    val lockEpoch = LocalWindowProtection.current.lockEpoch
    val openedUnder = remember { lockEpoch }
    val currentOnLocked by rememberUpdatedState(onLocked)
    LaunchedEffect(lockEpoch) {
        if (lockEpoch != openedUnder) currentOnLocked()
    }
}

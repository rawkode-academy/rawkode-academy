package academy.rawkode.dern.settings

import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.reauthentication.DEVICE_PROMPT_TEXT
import academy.rawkode.dern.ui.reauthentication.REAUTHENTICATION_PASSPHRASE_LABEL
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.window.DernAlertDialog
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp

/** The labels of [ChangeProtectionDialog]'s fields and choices. */
object ChangeProtectionLabels {
    const val TITLE = "Change how Dern unlocks"
    const val PASSPHRASE = "A passphrase"
    const val DEVICE_KEY = "Fingerprint, face or screen lock"
    const val NEW_PASSPHRASE = "New passphrase"
    const val REPEAT_PASSPHRASE = "Repeat the new passphrase"
    const val BIOMETRIC_ONLY = "Require re-pairing if biometrics change"
    const val CONFIRM = "Change"
    const val SHORT = "Use a passphrase of at least 8 characters."
    const val MISMATCH = "The two passphrases differ."
}

/**
 * Re-seals the keyring with a new protection. The user proves who they
 * are with the current one: a passphrase keyring types it here, and a
 * device-key keyring gets the system prompt after "Change". Rust checks
 * that proof before anything changes.
 *
 * Every typed value leaves its field as a [SecretInput] the moment it is
 * read, and every field is emptied then; [onConfirm] takes ownership (the
 * protection helpers wipe them). Nothing is kept in saved state, and a lock
 * closes the dialog through the screen that opened it.
 */
@Composable
fun ChangeProtectionDialog(
    currentMethod: ReauthenticationMethod,
    deviceKeyAvailable: Boolean,
    strongBiometricAvailable: Boolean,
    busy: Boolean,
    errorMessage: String?,
    onConfirm: (currentPassphrase: SecretInput?, choice: ProtectionChoice) -> Unit,
    onDismissRequest: () -> Unit,
) {
    val current = rememberSecretFieldState()
    val replacement = rememberSecretFieldState()
    val repeated = rememberSecretFieldState()
    var useDeviceKey by remember { mutableStateOf(false) }
    var biometricOnly by remember { mutableStateOf(false) }
    var localError by remember { mutableStateOf<String?>(null) }

    fun clearAll() {
        current.clear()
        replacement.clear()
        repeated.clear()
    }

    val needsCurrent = currentMethod == ReauthenticationMethod.Passphrase
    val canConfirm = !busy &&
        (!needsCurrent || !current.isEmpty) &&
        (useDeviceKey || (!replacement.isEmpty && !repeated.isEmpty))

    DernAlertDialog(
        onDismissRequest = {
            clearAll()
            onDismissRequest()
        },
        dismissOnClickOutside = false,
        title = { Text(ChangeProtectionLabels.TITLE) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (needsCurrent) {
                    SecretTextField(state = current, label = REAUTHENTICATION_PASSPHRASE_LABEL, enabled = !busy)
                } else {
                    Text(DEVICE_PROMPT_TEXT, style = MaterialTheme.typography.bodySmall)
                }
                Text("Unlock with", style = MaterialTheme.typography.titleSmall)
                ChoiceRow(ChangeProtectionLabels.PASSPHRASE, selected = !useDeviceKey, enabled = !busy) {
                    useDeviceKey = false
                }
                if (deviceKeyAvailable) {
                    ChoiceRow(ChangeProtectionLabels.DEVICE_KEY, selected = useDeviceKey, enabled = !busy) {
                        replacement.clear()
                        repeated.clear()
                        useDeviceKey = true
                    }
                }
                if (useDeviceKey) {
                    if (strongBiometricAvailable) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .toggleable(
                                    value = biometricOnly,
                                    enabled = !busy,
                                    role = Role.Switch,
                                    onValueChange = { biometricOnly = it },
                                )
                                .padding(vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(ChangeProtectionLabels.BIOMETRIC_ONLY, modifier = Modifier.weight(1f))
                            Switch(checked = biometricOnly, onCheckedChange = null, enabled = !busy)
                        }
                    }
                } else {
                    SecretTextField(state = replacement, label = ChangeProtectionLabels.NEW_PASSPHRASE, enabled = !busy)
                    SecretTextField(
                        state = repeated,
                        label = ChangeProtectionLabels.REPEAT_PASSPHRASE,
                        enabled = !busy,
                        supportingText = ChangeProtectionLabels.SHORT,
                    )
                }
                val shown = localError ?: errorMessage
                if (shown != null) Text(shown, color = MaterialTheme.colorScheme.error)
            }
        },
        confirmButton = {
            TextButton(
                enabled = canConfirm,
                onClick = {
                    localError = null
                    val currentPassphrase = if (needsCurrent) current.read() else null
                    val choice = if (useDeviceKey) {
                        ProtectionChoice.DeviceKey(biometricOnly = strongBiometricAvailable && biometricOnly)
                    } else {
                        val first = replacement.read()
                        val second = repeated.read()
                        val problem = when {
                            first.length < ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH -> ChangeProtectionLabels.SHORT
                            !first.sameCharactersAs(second) -> ChangeProtectionLabels.MISMATCH
                            else -> null
                        }
                        second.wipe()
                        if (problem != null) {
                            first.wipe()
                            currentPassphrase?.wipe()
                            clearAll()
                            localError = problem
                            return@TextButton
                        }
                        ProtectionChoice.Passphrase(first)
                    }
                    clearAll()
                    onConfirm(currentPassphrase, choice)
                },
            ) { Text(ChangeProtectionLabels.CONFIRM) }
        },
        dismissButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    clearAll()
                    onDismissRequest()
                },
            ) { Text("Cancel") }
        },
    )
}

@Composable
private fun ChoiceRow(label: String, selected: Boolean, enabled: Boolean, onSelect: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = onSelect)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null, enabled = enabled)
        Text(label, modifier = Modifier.padding(start = 12.dp))
    }
}

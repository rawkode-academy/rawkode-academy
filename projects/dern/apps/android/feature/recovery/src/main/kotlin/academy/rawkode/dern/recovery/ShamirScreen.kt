package academy.rawkode.dern.recovery

import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.qr.QrCode
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel

/** The label of the field that takes the secret to split. */
const val SECRET_TO_SPLIT_LABEL = "Secret to split"

/** The label of the field that takes the pasted shares. */
const val PASTED_SHARES_LABEL = "Shares, one per line"

/** The label of the Recover button. */
const val RECOVER_LABEL = "Recover secret"

/**
 * Recovery shares (Shamir M-of-N, §5 row 22 of the Android design): split
 * a secret into shares for trusted contacts, and recover it from any
 * threshold of them, including shares the Flutter app split.
 *
 * Both the typed secret and the pasted shares go through `SecretTextField`
 * (no keyboard learning, wiped once read). Shares and the recovered secret
 * are shown masked until revealed, never selectable, and copied only
 * through Rust's sensitive clipboard. A share's QR code comes from Rust.
 */
@Composable
fun ShamirScreen(
    shares: RecoveryShares,
    clipboard: SensitiveClipboard,
    modifier: Modifier = Modifier,
) {
    val viewModel = viewModel { ShamirViewModel(shares, clipboard) }
    ShamirScreen(viewModel, modifier)
}

/** [ShamirScreen] over an existing [viewModel]. */
@Composable
fun ShamirScreen(viewModel: ShamirViewModel, modifier: Modifier = Modifier) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val snackbars = LocalSnackbarHostState.current
    LaunchedEffect(state.notice) {
        val notice = state.notice ?: return@LaunchedEffect
        viewModel.noticeShown()
        snackbars?.showSnackbar(notice)
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text(
            "Split a secret into shares and give each to someone you trust. You choose how many shares " +
                "bring it back; anyone with fewer learns nothing.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        SplitSection(state, viewModel)
        RecoverSection(state, viewModel)
        state.error?.let { error ->
            Callout(error, tone = CalloutTone.Danger)
        }
    }

    state.qr?.let { qr ->
        DernAlertDialog(
            onDismissRequest = viewModel::closeQr,
            title = { Text("Share ${qr.index}") },
            text = {
                QrCode(
                    matrix = qr.matrix,
                    contentDescription = "QR code of share ${qr.index}",
                    modifier = Modifier.widthIn(max = 320.dp).fillMaxWidth(),
                )
            },
            confirmButton = { TextButton(onClick = viewModel::closeQr) { Text("Close") } },
        )
    }
}

@Composable
private fun SplitSection(state: ShamirUiState, viewModel: ShamirViewModel) {
    val secret = rememberSecretFieldState()
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionHeader("Split a secret")
        SecretTextField(state = secret, label = SECRET_TO_SPLIT_LABEL, enabled = !state.busy)
        DernGroup {
            Stepper(
                label = "Shares needed",
                value = state.threshold,
                onChange = viewModel::setThreshold,
                enabled = !state.busy,
            )
            Stepper(
                label = "Shares in total",
                value = state.total,
                onChange = viewModel::setTotal,
                enabled = !state.busy,
            )
        }
        Button(
            onClick = {
                // Read once and empty the field at once: the typed secret
                // never stays on screen after Split.
                val typed = secret.read()
                secret.clear()
                viewModel.split(typed)
            },
            enabled = !state.busy && !secret.isEmpty,
        ) { Text("Split into ${state.total} shares") }
        state.split?.let { SplitShares(it, viewModel) }
    }
}

@Composable
private fun SplitShares(split: SplitShares, viewModel: ShamirViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            "Any ${split.threshold} of these ${split.total} shares recover the secret. " +
                "Give each to a different person.",
            style = MaterialTheme.typography.bodyMedium,
        )
        Text(
            "Split ${split.fingerprint}",
            fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall,
        )
        for (share in split.shares) {
            DernGroup {
                GroupPanel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            "Share ${share.index} of ${split.total}",
                            style = MaterialTheme.typography.titleSmall,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = { viewModel.showQr(share.index) }) {
                            Icon(DernIcons.QrCode, contentDescription = "Show QR code of share ${share.index}")
                        }
                    }
                    SecretValueText(
                        value = share.encoded,
                        revealKey = split to share.index,
                        onCopy = { viewModel.copyShare(share.index) },
                    )
                }
            }
        }
        OutlinedButton(onClick = viewModel::clearSplit) { Text("Forget these shares") }
    }
}

@Composable
private fun RecoverSection(state: ShamirUiState, viewModel: ShamirViewModel) {
    val pasted = rememberSecretFieldState()
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionHeader("Recover a secret")
        SecretTextField(
            state = pasted,
            label = PASTED_SHARES_LABEL,
            multiline = true,
            enabled = !state.busy,
            supportingText = "Paste at least as many shares as the split needs.",
        )
        Button(
            onClick = {
                val shares = pasted.read()
                pasted.clear()
                viewModel.recover(shares)
            },
            enabled = !state.busy && !pasted.isEmpty,
        ) { Text(RECOVER_LABEL) }
        state.recovered?.let { recovered ->
            DernGroup {
                GroupPanel {
                    Text(
                        "Recovered from ${recovered.sharesUsed} shares, all checked " +
                            "(the split needs ${recovered.threshold})",
                        style = MaterialTheme.typography.titleSmall,
                    )
                    SecretValueText(
                        value = recovered.secret,
                        revealKey = recovered,
                        onCopy = viewModel::copyRecoveredSecret,
                    )
                }
            }
            OutlinedButton(onClick = viewModel::clearRecovered) { Text("Forget the secret") }
        }
    }
}

/** A whole number with − and + buttons. */
@Composable
private fun Stepper(label: String, value: Int, onChange: (Int) -> Unit, enabled: Boolean) {
    DernRow(
        title = label,
        trailing = {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) { StepperButtons(label, value, onChange, enabled) }
        },
    )
}

@Composable
private fun StepperButtons(label: String, value: Int, onChange: (Int) -> Unit, enabled: Boolean) {
    FilledTonalIconButton(onClick = { onChange(value - 1) }, enabled = enabled && value > MINIMUM_SHARES) {
        Icon(DernIcons.Remove, contentDescription = "Decrease $label")
    }
    Text(
        value.toString(),
        style = MaterialTheme.typography.titleMedium,
        modifier = Modifier.semantics { contentDescription = "$label: $value" },
    )
    FilledTonalIconButton(onClick = { onChange(value + 1) }, enabled = enabled && value < MAXIMUM_SHARES) {
        Icon(DernIcons.Add, contentDescription = "Increase $label")
    }
}

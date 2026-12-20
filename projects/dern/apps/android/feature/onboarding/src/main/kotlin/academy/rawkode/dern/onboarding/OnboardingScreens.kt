package academy.rawkode.dern.onboarding

import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.ui.text.SecretFieldState
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** Test tags of the onboarding screens. */
object OnboardingTags {
    const val WELCOME = "onboarding-welcome"
    const val SET_UP = "onboarding-set-up"
    const val SUBMIT = "onboarding-submit"
    const val PASSPHRASE = "onboarding-passphrase"
    const val CONFIRMATION = "onboarding-confirmation"
    const val ERROR = "onboarding-error"
}

/**
 * The onboarding graph: the welcome screen and the create, pair and recover
 * screens, with the pairing ticket and pairing code dialogs above them.
 *
 * @param onSetUpEnded a set-up ended: the root reads the status again, and
 *   shows the vaults when it succeeded.
 * @param signInCard the pending sign-in card, while a sign-in waits in the
 *   browser; it cancels and takes the pasted address through the arguments.
 * @param purgeSheet the PDS purge sheet "Reset existing Dern data on PDS"
 *   opens; `null` leaves the entry out.
 */
@Composable
fun OnboardingGraph(
    viewModel: OnboardingViewModel,
    onSetUpEnded: () -> Unit,
    signInCard: @Composable (onCancel: () -> Unit, onSubmitCallback: (String) -> Unit) -> Unit,
    modifier: Modifier = Modifier,
    purgeSheet: (@Composable (onClose: () -> Unit) -> Unit)? = null,
) {
    val state by viewModel.state.collectAsState()
    val approval by viewModel.pendingApproval.collectAsState()
    LaunchedEffect(viewModel) {
        viewModel.effect.collect { effect ->
            when (effect) {
                OnboardingEffect.SetUpEnded -> onSetUpEnded()
            }
        }
    }
    val onEvent = viewModel::onEvent
    val card: @Composable () -> Unit = {
        signInCard(
            { onEvent(OnboardingEvent.CancelSignIn) },
            { url -> onEvent(OnboardingEvent.SubmitSignInCallback(url)) },
        )
    }
    Surface(modifier = modifier.fillMaxSize()) {
        when (state.route) {
            OnboardingRoute.Welcome -> WelcomeScreen(
                state = state,
                onEvent = onEvent,
                purgeAvailable = purgeSheet != null,
            )
            else -> SetUpScreen(state = state, onEvent = onEvent, signInCard = card)
        }
    }

    val pending = approval
    val ticket = state.pairingTicket
    if (pending != null) {
        PairingCodeDialog(pending)
    } else if (ticket != null && state.pairingTicketVisible) {
        PairingTicketDialog(
            ticket = ticket,
            onCopy = { onEvent(OnboardingEvent.CopyPairingTicket) },
            onHide = { onEvent(OnboardingEvent.HidePairingTicket) },
        )
    }
    if (purgeSheet != null && state.purgeSheetOpen) {
        purgeSheet { onEvent(OnboardingEvent.ClosePurge) }
    }
}

/** Create, pair, recover, or reset the account's data on its PDS. */
@Composable
internal fun WelcomeScreen(
    state: OnboardingUiState,
    onEvent: (OnboardingEvent) -> Unit,
    purgeAvailable: Boolean,
) {
    OnboardingPage(modifier = Modifier.testTag(OnboardingTags.WELCOME)) {
        Text(
            text = "Dern",
            style = MaterialTheme.typography.headlineMedium,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Text(
            text = WELCOME_TAGLINE_TEXT,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Button(
            onClick = { onEvent(OnboardingEvent.OpenCreateAccount) },
            enabled = !state.busy,
            modifier = Modifier.fillMaxWidth(),
        ) { Text(CREATE_ACCOUNT_TEXT) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(
                onClick = { onEvent(OnboardingEvent.OpenPair) },
                enabled = !state.busy,
                modifier = Modifier.weight(1f),
            ) { Text(PAIR_DEVICE_TEXT) }
            OutlinedButton(
                onClick = { onEvent(OnboardingEvent.OpenRecover) },
                enabled = !state.busy,
                modifier = Modifier.weight(1f),
            ) { Text(RECOVER_TEXT) }
        }
        if (purgeAvailable) {
            TextButton(
                onClick = { onEvent(OnboardingEvent.OpenPurge) },
                enabled = !state.busy,
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) { Text(RESET_PDS_TEXT, color = MaterialTheme.colorScheme.error) }
        }
        Messages(state, onEvent)
    }
}

/**
 * Create an account, pair this device, or recover an account: the handle,
 * this device's name, and how its keyring is sealed. Back leaves the
 * screen, which ends its sign-in and abandons the operation.
 */
@Composable
internal fun SetUpScreen(
    state: OnboardingUiState,
    onEvent: (OnboardingEvent) -> Unit,
    signInCard: @Composable () -> Unit,
) {
    val form = state.form ?: return
    BackHandler { onEvent(OnboardingEvent.Back) }
    val passphrase = rememberSecretFieldState()
    val confirmation = rememberSecretFieldState()
    OnboardingPage(modifier = Modifier.testTag(OnboardingTags.SET_UP)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { onEvent(OnboardingEvent.Back) }) { Text(BACK_TEXT) }
        }
        Text(titleOf(form.route), style = MaterialTheme.typography.headlineSmall)
        Text(
            explanationOf(form.route),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        signInCard()
        TechnicalTextField(
            value = form.handle,
            onValueChange = { onEvent(OnboardingEvent.HandleChanged(it)) },
            label = HANDLE_LABEL,
            keyboardType = KeyboardType.Uri,
            enabled = !state.busy,
            modifier = Modifier.fillMaxWidth(),
        )
        TechnicalTextField(
            value = form.deviceName,
            onValueChange = { onEvent(OnboardingEvent.DeviceNameChanged(it)) },
            label = DEVICE_NAME_LABEL,
            enabled = !state.busy,
            modifier = Modifier.fillMaxWidth(),
        )
        if (form.route == OnboardingRoute.Pair) {
            TechnicalTextField(
                value = form.ticket,
                onValueChange = { onEvent(OnboardingEvent.TicketChanged(it)) },
                label = TICKET_LABEL,
                supportingText = TICKET_SUPPORTING_TEXT,
                keyboardType = KeyboardType.Uri,
                noLearning = true,
                enabled = !state.busy,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (form.route == OnboardingRoute.CreateAccount) {
            SwitchRow(
                title = BACKUP_PASSKEY_TITLE,
                subtitle = BACKUP_PASSKEY_SUBTITLE,
                checked = form.backupPasskey,
                enabled = !state.busy,
                onCheckedChange = { onEvent(OnboardingEvent.BackupPasskeyChanged(it)) },
            )
        }
        ProtectionSection(form, state, onEvent, passphrase, confirmation)
        Messages(state, onEvent)
        if (state.busy && state.pairingTicket != null && !state.pairingTicketVisible) {
            OutlinedButton(
                onClick = { onEvent(OnboardingEvent.ShowPairingTicket) },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(SHOW_TICKET_TEXT) }
        }
        Button(
            onClick = {
                val usesPassphrase = form.protection == KeyringProtection.Passphrase
                val typed = if (usesPassphrase) passphrase.read() else null
                val typedAgain = if (usesPassphrase) confirmation.read() else null
                passphrase.clear()
                confirmation.clear()
                onEvent(OnboardingEvent.Submit(typed, typedAgain))
            },
            enabled = !state.busy && ready(form, passphrase, confirmation),
            modifier = Modifier
                .fillMaxWidth()
                .testTag(OnboardingTags.SUBMIT),
        ) {
            if (state.busy) {
                CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp)
            } else {
                Text(submitLabelOf(form))
            }
        }
    }
}

@Composable
private fun ProtectionSection(
    form: SetUpForm,
    state: OnboardingUiState,
    onEvent: (OnboardingEvent) -> Unit,
    passphrase: SecretFieldState,
    confirmation: SecretFieldState,
) {
    Text(PROTECTION_TITLE, style = MaterialTheme.typography.titleMedium)
    Column(Modifier.selectableGroup()) {
        // The default comes first: the screen lock when the phone has one.
        if (state.deviceKeyAvailable) {
            ProtectionOption(
                label = DEVICE_KEY_OPTION_TEXT,
                selected = form.protection == KeyringProtection.DeviceKey,
                enabled = !state.busy,
                onSelect = { onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey)) },
            )
        }
        ProtectionOption(
            label = PASSPHRASE_OPTION_TEXT,
            selected = form.protection == KeyringProtection.Passphrase,
            enabled = !state.busy,
            onSelect = { onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.Passphrase)) },
        )
    }
    when (form.protection) {
        KeyringProtection.DeviceKey -> if (state.strongBiometricAvailable) {
            SwitchRow(
                title = BIOMETRIC_ONLY_TITLE,
                subtitle = BIOMETRIC_ONLY_SUBTITLE,
                checked = form.biometricOnly,
                enabled = !state.busy,
                onCheckedChange = { onEvent(OnboardingEvent.BiometricOnlyChanged(it)) },
            )
        }
        KeyringProtection.Passphrase -> {
            SecretTextField(
                state = passphrase,
                label = PASSPHRASE_LABEL,
                enabled = !state.busy,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag(OnboardingTags.PASSPHRASE),
            )
            val mismatched = !confirmation.isEmpty && confirmation.length != passphrase.length
            SecretTextField(
                state = confirmation,
                label = CONFIRMATION_LABEL,
                enabled = !state.busy,
                isError = mismatched,
                supportingText = if (mismatched) OnboardingViewModel.PASSPHRASE_MISMATCH_TEXT else null,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag(OnboardingTags.CONFIRMATION),
            )
        }
    }
}

@Composable
private fun ProtectionOption(label: String, selected: Boolean, enabled: Boolean, onSelect: () -> Unit) {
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

@Composable
private fun SwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(
                subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Switch(checked = checked, onCheckedChange = null, enabled = enabled)
    }
}

/** The error or notice of the last action, until the user dismisses it or acts again. */
@Composable
private fun Messages(state: OnboardingUiState, onEvent: (OnboardingEvent) -> Unit) {
    val error = state.error
    val notice = state.notice
    val text = error ?: notice ?: return
    Card(
        colors = if (error != null) {
            CardDefaults.cardColors(
                containerColor = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
            )
        } else {
            CardDefaults.cardColors()
        },
        modifier = Modifier
            .fillMaxWidth()
            .testTag(OnboardingTags.ERROR),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, modifier = Modifier.weight(1f).padding(vertical = 12.dp))
            TextButton(onClick = { onEvent(OnboardingEvent.DismissMessage) }) { Text(DISMISS_TEXT) }
        }
    }
}

@Composable
private fun OnboardingPage(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Box(
        modifier = modifier
            .fillMaxSize()
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState()),
        contentAlignment = Alignment.TopCenter,
    ) {
        Column(
            modifier = Modifier
                .widthIn(max = 560.dp)
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) { content() }
    }
}

/**
 * Whether the form may be submitted: the view model checks the same and
 * more (that both passphrases match) on submit, and Rust has the last word.
 */
private fun ready(form: SetUpForm, passphrase: SecretFieldState, confirmation: SecretFieldState): Boolean {
    if (form.handle.isBlank() || form.deviceName.isBlank()) return false
    if (form.protection == KeyringProtection.DeviceKey) return true
    return passphrase.length >= MINIMUM_PASSPHRASE_LENGTH && confirmation.length == passphrase.length
}

private const val MINIMUM_PASSPHRASE_LENGTH = ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH

internal fun titleOf(route: OnboardingRoute) = when (route) {
    OnboardingRoute.CreateAccount -> "Create passkey account"
    OnboardingRoute.Pair -> "Pair this device"
    OnboardingRoute.Recover -> "Recover Dern account"
    OnboardingRoute.Welcome -> "Dern"
}

internal fun explanationOf(route: OnboardingRoute) = when (route) {
    OnboardingRoute.CreateAccount ->
        "After signing in, return to Dern. Save a passkey, then verify that same passkey with the same " +
            "provider. Losing your only passkey can lock you out."
    OnboardingRoute.Pair ->
        "Sign in, then approve this device from a device that already uses Dern. Paste its pairing " +
            "ticket, or leave the ticket empty to show one here."
    OnboardingRoute.Recover -> "Sign in, then verify one enrolled passkey to recover this account."
    OnboardingRoute.Welcome -> WELCOME_TAGLINE_TEXT
}

internal fun submitLabelOf(form: SetUpForm) = when (form.route) {
    OnboardingRoute.CreateAccount ->
        if (form.backupPasskey) "Create account with two passkeys" else "Create account with one passkey"
    OnboardingRoute.Pair -> "Pair"
    OnboardingRoute.Recover -> "Recover"
    OnboardingRoute.Welcome -> ""
}

internal const val WELCOME_TAGLINE_TEXT = "Post-quantum encrypted passwords and secrets backed by ATProto spaces."
internal const val CREATE_ACCOUNT_TEXT = "Create new passkey account"
internal const val PAIR_DEVICE_TEXT = "Pair device"
internal const val RECOVER_TEXT = "Recover"
internal const val RESET_PDS_TEXT = "Reset existing Dern data on PDS"
internal const val BACK_TEXT = "Back"
internal const val HANDLE_LABEL = "Handle or DID"
internal const val DEVICE_NAME_LABEL = "Device name"
internal const val TICKET_LABEL = "Pairing ticket (optional)"
internal const val TICKET_SUPPORTING_TEXT = "Starts with dernpair:"
internal const val BACKUP_PASSKEY_TITLE = "Add a backup passkey (optional)"
internal const val BACKUP_PASSKEY_SUBTITLE =
    "After verifying the first passkey, save another with a different provider or a security key. " +
        "Either can recover your account."
internal const val PROTECTION_TITLE = "Device keyring protection"
internal const val PASSPHRASE_OPTION_TEXT = "Local passphrase"
internal const val DEVICE_KEY_OPTION_TEXT = "Biometrics or screen lock"
internal const val BIOMETRIC_ONLY_TITLE = "Require re-pairing if biometrics change"
internal const val BIOMETRIC_ONLY_SUBTITLE = "Binds the key to the fingerprints or face enrolled now."
internal const val PASSPHRASE_LABEL = "Local passphrase (at least 8 characters)"
internal const val CONFIRMATION_LABEL = "Confirm local passphrase"
internal const val SHOW_TICKET_TEXT = "Show pairing ticket"
internal const val DISMISS_TEXT = "Dismiss"

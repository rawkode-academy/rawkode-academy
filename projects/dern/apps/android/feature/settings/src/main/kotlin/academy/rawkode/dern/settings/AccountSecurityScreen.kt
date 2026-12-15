package academy.rawkode.dern.settings

import academy.rawkode.dern.autofill.ChromeThirdPartyMode
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewmodel.compose.viewModel

/** Text and tags of the Account & Security screen that tests and other screens refer to. */
object AccountSecurityLabels {
    const val SCREENSHOTS = "Allow screenshots"
    const val SCREENSHOTS_SUBTITLE = "Also allows screen recording, in Dern's own window only, until Dern locks."
    const val SCREENSHOTS_TITLE = "Allow screenshots until Dern locks?"
    const val SCREENSHOTS_TEXT =
        "Screenshots, screen sharing and recordings can capture visible passwords and codes. " +
            "Autofill and passkey sheets stay protected. Hide sensitive details before sharing."
    const val SCREENSHOTS_CONFIRM = "Allow"
    const val SIGN_IN_AGAIN = "Sign in again"
    const val CHANGE_PROTECTION = "Change how Dern unlocks"
    const val LOCK_NOW = "Lock Dern now"
    const val CLEAR_CLIPBOARD = "Clear now"
    const val COPY_TRUST_ANCHOR = "Copy trust anchor"
    const val COPY_DID = "Copy DID"
    const val DELETE_ALL = "Delete all Dern data from PDS"
    const val SWITCH = "Switch"
    const val SET_AUTOFILL = "Set as Android autofill provider"
    const val PROVIDER_SETTINGS = "Passwords and passkeys settings"
    const val AUTOFILL_ENABLED = "Enabled"
    const val AUTOFILL_NOT_ENABLED = "Not enabled"
    const val AUTOFILL_UNSUPPORTED = "Not supported on this device"
    const val LONGER_TIMEOUT_TEXT = "Keeping Dern unlocked longer needs you to confirm it is you."
    const val KEEP_UNLOCKED = "Keep unlocked briefly in background"
    const val KEEP_UNLOCKED_OFF = "Off: Dern locks as soon as you leave it."
    const val KEEP_UNLOCKED_TEXT =
        "Dern will stay unlocked for a while after you switch to another app, up to the idle timeout. " +
            "It still locks when the screen turns off."

    const val KEEP_UNLOCKED_TAG = "account-security-keep-unlocked"

    /** The switch's subtitle while Rust keeps Dern unlocked for [seconds] in the background. */
    fun keepUnlockedOn(seconds: ULong) = "Up to ${describeSeconds(seconds)} after you leave Dern."

    const val SCREENSHOTS_TAG = "account-security-screenshots"
    const val AUTOFILL_CARD_TAG = "account-security-autofill"
    const val AUTOFILL_STATUS_TAG = "account-security-autofill-status"

    /** The label of the button that opens Chrome channel [displayName]'s autofill settings. */
    fun enableIn(displayName: String) = "Enable in $displayName"

    /** The idle timeout chip for [seconds]. */
    fun idleTimeout(seconds: ULong) = describeSeconds(seconds)
}

/**
 * Account & Security: the account and its profiles, signing in again, how
 * the keyring unlocks, auto-lock and privacy (screenshots, the idle
 * timeout, the clipboard expiry, Lock now), the trust anchor, the Danger
 * Zone entry, and the Autofill & Passkeys card, which refreshes on every
 * resume.
 *
 * [onSwitchAccount] and [onSignInAgain] go to the unlocked shell, which
 * ends the session before an account switch and signs in again without
 * changing the root. [onOpenPurge] opens the PDS purge.
 */
@Composable
fun AccountSecurityScreen(
    dependencies: SettingsDependencies,
    onSwitchAccount: (did: String) -> Unit,
    onSignInAgain: () -> Unit,
    onOpenPurge: () -> Unit,
) {
    val viewModel: AccountSecurityViewModel = viewModel(factory = AccountSecurityViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    val snackbars = LocalSnackbarHostState.current
    LaunchedEffect(state.message) {
        val message = state.message ?: return@LaunchedEffect
        snackbars?.showSnackbar(message)
        viewModel.messageShown()
    }
    LifecycleResumeEffect(viewModel) {
        viewModel.refreshAutofill()
        onPauseOrDispose {}
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(24.dp),
    ) {
        AccountSection(state, viewModel, onSwitchAccount, onSignInAgain)
        AutoLockSection(state, viewModel)
        TrustAnchorSection(state, viewModel)
        DangerZone(onOpenPurge)
        AutofillPasskeysCard(state.autofill, viewModel)
    }

    Dialogs(state, viewModel)
}

@Composable
private fun AccountSection(
    state: AccountSecurityUiState,
    viewModel: AccountSecurityViewModel,
    onSwitchAccount: (String) -> Unit,
    onSignInAgain: () -> Unit,
) {
    Section("Active identity") {
        val account = state.account
        val active = state.profiles.firstOrNull { it.active }
        ListItem(headlineContent = { Text("Handle") }, supportingContent = { Text(active?.handle ?: "—") })
        ListItem(
            headlineContent = { Text("DID") },
            supportingContent = { Text(account?.did ?: "—") },
            trailingContent = {
                TextButton(enabled = account != null, onClick = viewModel::copyDid) { Text(AccountSecurityLabels.COPY_DID) }
            },
        )
        ListItem(
            headlineContent = { Text("This device") },
            supportingContent = { Text(account?.let { "${it.deviceName} (${it.deviceId})" } ?: "—") },
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onSignInAgain) { Text(AccountSecurityLabels.SIGN_IN_AGAIN) }
            OutlinedButton(
                enabled = state.reauthenticationMethod != null,
                onClick = viewModel::onChangeProtection,
            ) { Text(AccountSecurityLabels.CHANGE_PROTECTION) }
        }
    }
    if (state.profiles.size > 1) {
        Section("Accounts on this device") {
            for (profile in state.profiles) {
                ListItem(
                    headlineContent = { Text(profile.label) },
                    supportingContent = { Text(profile.handle ?: profile.did) },
                    trailingContent = {
                        if (profile.active) {
                            Text("Active", color = MaterialTheme.colorScheme.primary)
                        } else {
                            TextButton(onClick = { onSwitchAccount(profile.did) }) { Text(AccountSecurityLabels.SWITCH) }
                        }
                    },
                )
            }
        }
    }
}

@Composable
private fun AutoLockSection(state: AccountSecurityUiState, viewModel: AccountSecurityViewModel) {
    Section("Auto-lock and privacy") {
        ListItem(
            modifier = Modifier
                .testTag(AccountSecurityLabels.SCREENSHOTS_TAG)
                .toggleable(
                    value = state.screenshotsAllowed,
                    role = Role.Switch,
                    onValueChange = viewModel::onScreenshotsToggled,
                ),
            headlineContent = { Text(AccountSecurityLabels.SCREENSHOTS) },
            supportingContent = { Text(AccountSecurityLabels.SCREENSHOTS_SUBTITLE) },
            trailingContent = { Switch(checked = state.screenshotsAllowed, onCheckedChange = null) },
        )
        Text("Lock after inactivity", style = MaterialTheme.typography.bodyLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (seconds in AccountSecurityViewModel.IDLE_TIMEOUT_CHOICES) {
                FilterChip(
                    enabled = state.idleTimeoutSeconds != null && !state.busy,
                    selected = state.idleTimeoutSeconds == seconds,
                    onClick = { viewModel.onIdleTimeoutPicked(seconds) },
                    label = { Text(AccountSecurityLabels.idleTimeout(seconds)) },
                )
            }
        }
        val grace = state.backgroundGraceSeconds
        val keeping = grace != null && grace > 0uL
        ListItem(
            modifier = Modifier
                .testTag(AccountSecurityLabels.KEEP_UNLOCKED_TAG)
                .toggleable(
                    value = keeping,
                    enabled = grace != null && !state.busy,
                    role = Role.Switch,
                    onValueChange = viewModel::onKeepUnlockedInBackgroundToggled,
                ),
            headlineContent = { Text(AccountSecurityLabels.KEEP_UNLOCKED) },
            supportingContent = {
                Text(if (grace != null && grace > 0uL) AccountSecurityLabels.keepUnlockedOn(grace) else AccountSecurityLabels.KEEP_UNLOCKED_OFF)
            },
            trailingContent = { Switch(checked = keeping, enabled = grace != null && !state.busy, onCheckedChange = null) },
        )
        Text(
            if (keeping) {
                "Dern also locks when the screen turns off."
            } else {
                "Dern also locks when the screen turns off and when you leave the app."
            },
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        ListItem(
            headlineContent = { Text("Sensitive clipboard expiry") },
            supportingContent = {
                val expiry = state.clipboardExpirySeconds
                Text(if (expiry == null) "Clears automatically" else "Clears automatically after ${describeSeconds(expiry)}")
            },
            trailingContent = {
                TextButton(onClick = viewModel::clearClipboard) { Text(AccountSecurityLabels.CLEAR_CLIPBOARD) }
            },
        )
        FilledTonalButton(onClick = viewModel::lockNow) { Text(AccountSecurityLabels.LOCK_NOW) }
    }
}

@Composable
private fun TrustAnchorSection(state: AccountSecurityUiState, viewModel: AccountSecurityViewModel) {
    Section("Root trust anchor") {
        Text(
            "Compare this fingerprint with your other devices. It is not a secret.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(state.trustAnchor ?: "—", style = MaterialTheme.typography.bodyMedium)
        OutlinedButton(enabled = state.trustAnchor != null, onClick = viewModel::copyTrustAnchor) {
            Text(AccountSecurityLabels.COPY_TRUST_ANCHOR)
        }
    }
}

@Composable
private fun DangerZone(onOpenPurge: () -> Unit) {
    Section("Danger zone") {
        Text(
            "Deletes this account's Dern records from its PDS. This cannot be undone.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Button(
            onClick = onOpenPurge,
            colors = ButtonDefaults.buttonColors(
                containerColor = MaterialTheme.colorScheme.error,
                contentColor = MaterialTheme.colorScheme.onError,
            ),
        ) { Text(AccountSecurityLabels.DELETE_ALL) }
    }
}

@Composable
private fun AutofillPasskeysCard(card: AutofillCardState?, viewModel: AccountSecurityViewModel) {
    Card(
        modifier = Modifier.fillMaxWidth().testTag(AccountSecurityLabels.AUTOFILL_CARD_TAG),
        colors = CardDefaults.cardColors(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("System autofill and passkeys", style = MaterialTheme.typography.titleMedium)
            Text(
                "Autofill logins, payment cards, identities and, on Android 14 and later, passkeys across apps and browsers.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            val status = card?.status
            val statusText = when {
                status == null -> "Checking…"
                !status.supported -> AccountSecurityLabels.AUTOFILL_UNSUPPORTED
                status.enabled -> AccountSecurityLabels.AUTOFILL_ENABLED
                else -> AccountSecurityLabels.AUTOFILL_NOT_ENABLED
            }
            Text(
                statusText,
                modifier = Modifier.testTag(AccountSecurityLabels.AUTOFILL_STATUS_TAG),
                style = MaterialTheme.typography.labelLarge,
                color = if (status?.enabled == true) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            val needingSetup = card?.chromeChannels.orEmpty().filter { it.mode != ChromeThirdPartyMode.ENABLED }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(enabled = status?.supported == true, onClick = viewModel::setAsAutofillService) {
                    Text(AccountSecurityLabels.SET_AUTOFILL)
                }
                for (channel in needingSetup) {
                    OutlinedButton(onClick = { viewModel.openChromeAutofillSettings(channel.packageName) }) {
                        Text(AccountSecurityLabels.enableIn(channel.displayName))
                    }
                }
                OutlinedButton(onClick = viewModel::openCredentialProviderSettings) {
                    Text(AccountSecurityLabels.PROVIDER_SETTINGS)
                }
            }
            val channels = card?.chromeChannels.orEmpty()
            val chromeText = when {
                channels.isNotEmpty() && needingSetup.isEmpty() -> "Chrome third-party autofill is enabled."
                needingSetup.any { it.mode == ChromeThirdPartyMode.DISABLED } ->
                    "Chrome is still using its built-in autofill. Turn on \"Autofill using another service\" so Dern appears for websites."
                needingSetup.isNotEmpty() ->
                    "In Chrome, turn on Settings → Autofill services → Autofill using another service so websites reach Dern."
                else ->
                    "Using Chrome? Turn on Chrome → Settings → Autofill services → Autofill using another service so passkeys reach Dern."
            }
            Text(chromeText, style = MaterialTheme.typography.bodySmall)
            Text(
                "Not seeing suggestions in Gboard? Check Gboard → Text correction → Show suggestion strip.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun Dialogs(state: AccountSecurityUiState, viewModel: AccountSecurityViewModel) {
    when (val dialog = state.dialog) {
        null -> Unit
        is AccountSecurityDialog.ConfirmScreenshots -> ConfirmDialog(
            title = AccountSecurityLabels.SCREENSHOTS_TITLE,
            message = AccountSecurityLabels.SCREENSHOTS_TEXT,
            confirmLabel = AccountSecurityLabels.SCREENSHOTS_CONFIRM,
            onConfirm = viewModel::confirmScreenshots,
            onDismissRequest = viewModel::dismissDialog,
        )
        is AccountSecurityDialog.LoosenIdleTimeout -> ReauthenticationDialog(
            title = ReauthenticationScope.LoosenPolicy.title,
            message = "${AccountSecurityLabels.LONGER_TIMEOUT_TEXT} Dern will lock after ${describeSeconds(dialog.seconds)} without activity" +
                if ((state.backgroundGraceSeconds ?: 0uL) > 0uL) {
                    " and stay unlocked for up to ${describeSeconds(dialog.seconds)} after you leave it."
                } else {
                    "."
                },
            passphraseRequired = state.reauthenticationMethod == ReauthenticationMethod.Passphrase,
            onConfirm = viewModel::confirmLongerIdleTimeout,
            onDismissRequest = viewModel::dismissDialog,
            errorMessage = state.dialogError,
            busy = state.busy,
        )
        AccountSecurityDialog.KeepUnlockedInBackground -> ReauthenticationDialog(
            title = ReauthenticationScope.LoosenPolicy.title,
            message = "${AccountSecurityLabels.LONGER_TIMEOUT_TEXT} ${AccountSecurityLabels.KEEP_UNLOCKED_TEXT}",
            passphraseRequired = state.reauthenticationMethod == ReauthenticationMethod.Passphrase,
            onConfirm = viewModel::confirmKeepUnlockedInBackground,
            onDismissRequest = viewModel::dismissDialog,
            errorMessage = state.dialogError,
            busy = state.busy,
        )
        AccountSecurityDialog.ChangeProtection -> ChangeProtectionDialog(
            currentMethod = state.reauthenticationMethod ?: ReauthenticationMethod.Passphrase,
            deviceKeyAvailable = state.deviceKeyAvailable,
            strongBiometricAvailable = state.strongBiometricAvailable,
            busy = state.busy,
            errorMessage = state.dialogError,
            onConfirm = viewModel::changeProtection,
            onDismissRequest = viewModel::dismissDialog,
        )
    }
}

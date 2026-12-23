package academy.rawkode.dern.settings

import academy.rawkode.dern.autofill.ChromeThirdPartyMode
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.DernChip
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.theme.mono
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewmodel.compose.viewModel

/** Text and tags of the account and security screens that tests and other screens refer to. */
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
    const val DELETE_ALL = "Delete all Dern data"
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
    fun idleTimeout(seconds: ULong) =
        if (seconds % 60uL == 0uL) "${seconds / 60uL} min" else describeSeconds(seconds)
}

/** The three screens over one [AccountSecurityViewModel], each with one subject. */
enum class AccountSecurityPage {
    /** When Dern locks, how it unlocks, and what others may see of it. */
    Locking,

    /** Filling in other apps: the state of Android's and Chrome's settings, and the browsers the user trusts. */
    Autofill,

    /** The account and its profiles, signing in again, the trust anchor and the Danger Zone entry. */
    Account,
}

/**
 * One [page] of the account and security settings. The autofill status is
 * read again on every resume.
 *
 * [onSwitchAccount] and [onSignInAgain] go to the unlocked shell, which
 * ends the session before an account switch and signs in again without
 * changing the root. [onOpenPurge] opens the PDS purge.
 */
@Composable
fun AccountSecurityScreen(
    dependencies: SettingsDependencies,
    page: AccountSecurityPage,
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
            .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        when (page) {
            AccountSecurityPage.Locking -> {
                AutoLockSection(state, viewModel)
                PrivacySection(state, viewModel)
            }
            AccountSecurityPage.Autofill -> {
                AutofillPasskeysCard(state.autofill, viewModel)
                TrustedAppsSection(dependencies)
            }
            AccountSecurityPage.Account -> {
                AccountSection(state, viewModel, onSwitchAccount, onSignInAgain)
                TrustAnchorSection(state, viewModel)
                DangerZone(onOpenPurge)
            }
        }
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
    val account = state.account
    val active = state.profiles.firstOrNull { it.active }
    DernGroup {
        DernRow(
            title = active?.handle ?: account?.did ?: "—",
            subtitle = account?.did?.takeIf { active?.handle != null },
            subtitleMaxLines = 1,
            leading = { RowIcon(DernIcons.Person) },
            action = {
                CopyButton(viewModel::copyDid, enabled = account != null, label = AccountSecurityLabels.COPY_DID)
            },
        )
        DernRow(
            title = account?.deviceName ?: "—",
            subtitle = "This device",
            leading = { RowIcon(DernIcons.PhoneLock) },
        )
        DernRow(
            title = AccountSecurityLabels.SIGN_IN_AGAIN,
            subtitle = "If syncing stopped working",
            onClick = onSignInAgain,
            leading = { RowIcon(DernIcons.Login) },
        )
    }
    if (state.profiles.size > 1) {
        DernGroup(title = "Accounts on this device") {
            for (profile in state.profiles) {
                DernRow(
                    title = profile.label,
                    subtitle = profile.handle ?: profile.did,
                    subtitleMaxLines = 1,
                    leading = { ItemIcon(profile.label) },
                    action = {
                        if (profile.active) {
                            Text(
                                "Active",
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.padding(end = 12.dp),
                            )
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
    val grace = state.backgroundGraceSeconds
    val keeping = grace != null && grace > 0uL
    DernGroup {
        GroupPanel {
            Text("Lock after inactivity", style = MaterialTheme.typography.bodyLarge)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (seconds in AccountSecurityViewModel.IDLE_TIMEOUT_CHOICES) {
                    DernChip(
                        label = AccountSecurityLabels.idleTimeout(seconds),
                        selected = state.idleTimeoutSeconds == seconds,
                        onClick = { viewModel.onIdleTimeoutPicked(seconds) },
                        enabled = state.idleTimeoutSeconds != null && !state.busy,
                    )
                }
            }
            Text(
                if (keeping) {
                    "Dern also locks when the screen turns off."
                } else {
                    "Dern also locks when the screen turns off and when you leave the app."
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        SwitchRow(
            title = AccountSecurityLabels.KEEP_UNLOCKED,
            subtitle = if (grace != null && grace > 0uL) {
                AccountSecurityLabels.keepUnlockedOn(grace)
            } else {
                AccountSecurityLabels.KEEP_UNLOCKED_OFF
            },
            checked = keeping,
            enabled = grace != null && !state.busy,
            onCheckedChange = viewModel::onKeepUnlockedInBackgroundToggled,
            modifier = Modifier.testTag(AccountSecurityLabels.KEEP_UNLOCKED_TAG),
            icon = DernIcons.Schedule,
        )
        DernRow(
            title = AccountSecurityLabels.CHANGE_PROTECTION,
            subtitle = when (state.reauthenticationMethod) {
                null -> null
                ReauthenticationMethod.Passphrase -> "Now with a passphrase"
                ReauthenticationMethod.DeviceKey -> "Now with this device's biometrics or screen lock"
            },
            enabled = state.reauthenticationMethod != null,
            onClick = viewModel::onChangeProtection,
            leading = { RowIcon(DernIcons.Fingerprint) },
            trailing = { RowChevron() },
        )
        DernRow(
            title = AccountSecurityLabels.LOCK_NOW,
            onClick = viewModel::lockNow,
            leading = { RowIcon(DernIcons.Lock) },
        )
    }
}

@Composable
private fun PrivacySection(state: AccountSecurityUiState, viewModel: AccountSecurityViewModel) {
    DernGroup(title = "Privacy") {
        SwitchRow(
            title = AccountSecurityLabels.SCREENSHOTS,
            subtitle = AccountSecurityLabels.SCREENSHOTS_SUBTITLE,
            checked = state.screenshotsAllowed,
            onCheckedChange = viewModel::onScreenshotsToggled,
            modifier = Modifier.testTag(AccountSecurityLabels.SCREENSHOTS_TAG),
            icon = DernIcons.Visibility,
        )
        val expiry = state.clipboardExpirySeconds
        DernRow(
            title = "Copied secrets",
            subtitle = if (expiry == null) {
                "Cleared automatically"
            } else {
                "Cleared automatically after ${describeSeconds(expiry)}"
            },
            leading = { RowIcon(DernIcons.Copy) },
            action = {
                TextButton(onClick = viewModel::clearClipboard) { Text(AccountSecurityLabels.CLEAR_CLIPBOARD) }
            },
        )
    }
}

@Composable
private fun TrustAnchorSection(state: AccountSecurityUiState, viewModel: AccountSecurityViewModel) {
    DernGroup(title = "Trust anchor") {
        DernRow(
            title = "Fingerprint",
            subtitle = "Compare it with your other devices. It is not a secret.",
            leading = { RowIcon(DernIcons.License) },
            action = {
                CopyButton(
                    viewModel::copyTrustAnchor,
                    enabled = state.trustAnchor != null,
                    label = AccountSecurityLabels.COPY_TRUST_ANCHOR,
                )
            },
            below = {
                Text(
                    state.trustAnchor ?: "—",
                    style = MaterialTheme.typography.bodyMedium.mono(),
                    modifier = Modifier.padding(top = 4.dp),
                )
            },
        )
    }
}

@Composable
private fun DangerZone(onOpenPurge: () -> Unit) {
    DernGroup(title = "Danger zone") {
        DernRow(
            title = AccountSecurityLabels.DELETE_ALL,
            subtitle = "Removes this account's Dern records from its server. This cannot be undone.",
            subtitleMaxLines = 3,
            destructive = true,
            onClick = onOpenPurge,
            leading = {
                RowIcon(
                    DernIcons.Delete,
                    tint = MaterialTheme.colorScheme.error,
                )
            },
        )
    }
}

@Composable
private fun AutofillPasskeysCard(card: AutofillCardState?, viewModel: AccountSecurityViewModel) {
    val status = card?.status
    val statusText = when {
        status == null -> "Checking…"
        !status.supported -> AccountSecurityLabels.AUTOFILL_UNSUPPORTED
        status.enabled -> AccountSecurityLabels.AUTOFILL_ENABLED
        else -> AccountSecurityLabels.AUTOFILL_NOT_ENABLED
    }
    val channels = card?.chromeChannels.orEmpty()
    val needingSetup = channels.filter { it.mode != ChromeThirdPartyMode.ENABLED }
    DernGroup(modifier = Modifier.testTag(AccountSecurityLabels.AUTOFILL_CARD_TAG)) {
        GroupPanel {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                RowIcon(DernIcons.Edit)
                Column(Modifier.weight(1f)) {
                    Text("Fill in other apps", style = MaterialTheme.typography.bodyLarge)
                    Text(
                        "Logins, cards, identities and passkeys, in apps and browsers.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Text(
                    statusText,
                    modifier = Modifier.testTag(AccountSecurityLabels.AUTOFILL_STATUS_TAG),
                    style = MaterialTheme.typography.labelLarge,
                    color = if (status?.enabled == true) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )
            }
        }
        DernRow(
            title = AccountSecurityLabels.SET_AUTOFILL,
            enabled = status?.supported == true,
            onClick = viewModel::setAsAutofillService,
            leading = { RowIcon(DernIcons.Edit) },
            trailing = { OpensElsewhere() },
        )
        for (channel in needingSetup) {
            DernRow(
                title = AccountSecurityLabels.enableIn(channel.displayName),
                onClick = { viewModel.openChromeAutofillSettings(channel.packageName) },
                leading = { RowIcon(DernIcons.Web) },
                trailing = { OpensElsewhere() },
            )
        }
        DernRow(
            title = AccountSecurityLabels.PROVIDER_SETTINGS,
            onClick = viewModel::openCredentialProviderSettings,
            leading = { RowIcon(DernIcons.Fingerprint) },
            trailing = { OpensElsewhere() },
        )
    }
    val chromeText = when {
        channels.isNotEmpty() && needingSetup.isEmpty() -> "Chrome third-party autofill is enabled."
        needingSetup.any { it.mode == ChromeThirdPartyMode.DISABLED } ->
            "Chrome is still using its built-in autofill. Turn on \"Autofill using another service\" so Dern appears for websites."
        needingSetup.isNotEmpty() ->
            "In Chrome, turn on Settings → Autofill services → Autofill using another service so websites reach Dern."
        else ->
            "Using Chrome? Turn on Chrome → Settings → Autofill services → Autofill using another service so passkeys reach Dern."
    }
    Callout("$chromeText\n\nNot seeing suggestions in Gboard? Check Gboard → Text correction → Show suggestion strip.")
}

/** The icon of a row that opens a page of Android's or another app's settings. */
@Composable
private fun OpensElsewhere() {
    Icon(DernIcons.OpenInNew, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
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

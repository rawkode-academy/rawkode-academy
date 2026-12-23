package academy.rawkode.dern.purge

import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.text.TypedConfirmationField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.theme.mono
import academy.rawkode.dern.ui.window.DernAlertDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.flow.StateFlow

/** Test tags of the purge sheet and the summary. */
object PurgeTags {
    const val SHEET = "purge-sheet"
    const val HANDLE = "purge-handle"
    const val INSPECT = "purge-inspect"
    const val PLAN = "purge-plan"
    const val CONFIRM_DID = "purge-confirm-did"
    const val PASSPHRASE = "purge-passphrase"
    const val PURGE = "purge-execute"
    const val ERROR = "purge-error"
    const val CLOSE = "purge-close"
    const val SUMMARY = "purge-summary"
}

internal const val SIGNED_OUT_TITLE = "Reset existing Dern data on PDS"
internal const val SIGNED_IN_TITLE = "Delete all Dern data from PDS"
internal const val EXPLANATION_TEXT = "Removes all Dern public identity records, owned vault spaces and pairing " +
    "mailboxes from your ATProto PDS. Shared spaces owned by other accounts are left intact."
internal const val INSPECT_TEXT = "Inspect Dern PDS data"
internal const val PURGE_TEXT = "Permanently delete Dern PDS data"
internal const val CONFIRM_PROMPT_TEXT = "Type the exact account DID above to confirm permanent deletion:"
internal const val PASSPHRASE_LABEL = "Current local passphrase"
internal const val DEVICE_PROMPT_TEXT = "You will confirm it is you with your screen lock or biometrics."
internal const val SUMMARY_TITLE = "PDS purge complete"
internal const val RETRY_TEXT = "Try again"

/**
 * The PDS purge as a bottom sheet, for the welcome screen. Closing it, by
 * the close button, Back or a tap outside, cancels a sign-in it started;
 * so does its view model being cleared any other way.
 * [signInCard] is the pending sign-in card, with the sheet's cancel and
 * callback actions.
 */
// DernBottomSheet's default sheet state is Material 3's experimental API.
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PdsPurgeSheet(
    viewModel: PdsPurgeViewModel,
    onClose: () -> Unit,
    signInCard: @Composable (onCancel: () -> Unit, onSubmitCallback: (String) -> Unit) -> Unit = { _, _ -> },
) {
    val close = {
        viewModel.onEvent(PdsPurgeEvent.Close)
        onClose()
    }
    DernBottomSheet(onDismissRequest = close, modifier = Modifier.testTag(PurgeTags.SHEET)) {
        PdsPurgeContent(viewModel, onClose = close, signInCard = signInCard)
    }
}

/** The PDS purge as a full page, for the Danger Zone; Back and the close button leave it. */
@Composable
fun PdsPurgeScreen(viewModel: PdsPurgeViewModel, onClose: () -> Unit) {
    val close = {
        viewModel.onEvent(PdsPurgeEvent.Close)
        onClose()
    }
    BackHandler(onBack = close)
    Surface(Modifier.fillMaxSize().testTag(PurgeTags.SHEET)) {
        Column(Modifier.safeDrawingPadding()) {
            PdsPurgeContent(viewModel, onClose = close, signInCard = { _, _ -> })
        }
    }
}

/**
 * A [PdsPurgeViewModel] owned by this composition: cleared when the sheet
 * leaves it, so every opening starts afresh. The welcome screen's sheet
 * uses it; the Danger Zone's page lives in its route's session store.
 */
@Composable
fun rememberPdsPurgeViewModel(mode: PurgeMode, service: PurgeService, runner: PurgeRunner): PdsPurgeViewModel {
    val owner = remember {
        object : ViewModelStoreOwner {
            override val viewModelStore = ViewModelStore()
        }
    }
    DisposableEffect(owner) { onDispose { owner.viewModelStore.clear() } }
    return viewModel(
        viewModelStoreOwner = owner,
        factory = viewModelFactory { initializer { PdsPurgeViewModel(mode, service, runner) } },
    )
}

@Composable
private fun PdsPurgeContent(
    viewModel: PdsPurgeViewModel,
    onClose: () -> Unit,
    signInCard: @Composable (onCancel: () -> Unit, onSubmitCallback: (String) -> Unit) -> Unit,
) {
    val state by viewModel.state.collectAsState()
    val passphrase = rememberSecretFieldState()
    LaunchedEffect(state.finished) { if (state.finished) onClose() }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row {
            Text(
                text = if (state.mode == PurgeMode.SignedOut) SIGNED_OUT_TITLE else SIGNED_IN_TITLE,
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onClose, modifier = Modifier.testTag(PurgeTags.CLOSE)) { Text("Close") }
        }
        Text(
            text = EXPLANATION_TEXT,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (state.mode == PurgeMode.SignedOut && state.plan == null) {
            TechnicalTextField(
                value = state.handle,
                onValueChange = { viewModel.onEvent(PdsPurgeEvent.HandleChanged(it)) },
                label = "Handle or DID",
                keyboardType = KeyboardType.Uri,
                enabled = !state.busy,
                modifier = Modifier.fillMaxWidth().testTag(PurgeTags.HANDLE),
            )
            Button(
                onClick = { viewModel.onEvent(PdsPurgeEvent.Inspect) },
                enabled = state.canInspect,
                modifier = Modifier.fillMaxWidth().testTag(PurgeTags.INSPECT),
            ) { Text(INSPECT_TEXT) }
        }
        if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (state.mode == PurgeMode.SignedOut && state.busy) {
            signInCard(
                { viewModel.onEvent(PdsPurgeEvent.CancelSignIn) },
                { url -> viewModel.onEvent(PdsPurgeEvent.SubmitSignInCallback(url)) },
            )
        }
        state.errorMessage?.let { message ->
            Text(
                text = message,
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.testTag(PurgeTags.ERROR),
            )
            if (state.mode == PurgeMode.SignedIn && state.plan == null && !state.busy) {
                OutlinedButton(onClick = { viewModel.onEvent(PdsPurgeEvent.Retry) }) { Text(RETRY_TEXT) }
            }
        }
        state.plan?.let { plan ->
            PlanCard(plan)
            Text(CONFIRM_PROMPT_TEXT, style = MaterialTheme.typography.labelLarge)
            TypedConfirmationField(
                expected = plan.did,
                value = state.confirmation,
                onValueChange = { viewModel.onEvent(PdsPurgeEvent.ConfirmationChanged(it)) },
                label = "Confirm DID",
                modifier = Modifier.fillMaxWidth().testTag(PurgeTags.CONFIRM_DID),
            )
            if (state.mode == PurgeMode.SignedIn) {
                if (state.passphraseRequired) {
                    SecretTextField(
                        state = passphrase,
                        label = PASSPHRASE_LABEL,
                        enabled = !state.busy,
                        modifier = Modifier.fillMaxWidth().testTag(PurgeTags.PASSPHRASE),
                    )
                } else {
                    Text(
                        DEVICE_PROMPT_TEXT,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Button(
                onClick = {
                    val secret = if (state.passphraseRequired) passphrase.read() else null
                    passphrase.clear()
                    viewModel.onEvent(PdsPurgeEvent.Purge(secret))
                },
                enabled = state.canPurge(passphraseGiven = !passphrase.isEmpty),
                colors = ButtonDefaults.buttonColors(
                    containerColor = MaterialTheme.colorScheme.error,
                    contentColor = MaterialTheme.colorScheme.onError,
                ),
                modifier = Modifier.fillMaxWidth().testTag(PurgeTags.PURGE),
            ) { Text(PURGE_TEXT) }
        }
    }
}

@Composable
private fun PlanCard(plan: PurgePlan) {
    Card(Modifier.fillMaxWidth().testTag(PurgeTags.PLAN)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                "Target account DID",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            // Not selectable: the user types it to confirm.
            Text(plan.did, style = MaterialTheme.typography.bodyLarge.mono())
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            CountRow("Public Dern records", plan.publicRecords)
            CountRow("Owned vault spaces", plan.vaultSpaces)
            CountRow("Pairing spaces", plan.pairingSpaces)
            CountRow("Own space records", plan.spaceRecords)
            CountRow("Shared spaces skipped (kept intact)", plan.sharedSpacesKept)
        }
    }
}

@Composable
private fun CountRow(label: String, count: Int) {
    Row(Modifier.fillMaxWidth()) {
        Text(label, modifier = Modifier.weight(1f))
        Text(count.toString(), fontWeight = FontWeight.Bold)
    }
}

/** What the summary says: counts only. */
internal fun summaryText(summary: PurgeSummary): String =
    "Deleted ${summary.publicRecords} public records, ${summary.spaceRecords} space records, " +
        "${summary.vaultSpaces} vault space(s) and ${summary.pairingSpaces} pairing space(s). " +
        "Skipped ${summary.sharedSpacesKept} shared space(s)."

/**
 * The last purge's summary above the root, until dismissed (§6.6). It is
 * drawn outside the session, and opened again after every lock so the
 * dialog's lock shield never hides it: it holds no secret.
 */
@Composable
fun PurgeSummaryOverlay(summary: StateFlow<PurgeSummary?>, lockEpoch: Long, onDismiss: () -> Unit) {
    val current by summary.collectAsState()
    val shown = current ?: return
    key(lockEpoch) {
        DernAlertDialog(
            onDismissRequest = onDismiss,
            modifier = Modifier.testTag(PurgeTags.SUMMARY),
            title = { Text(SUMMARY_TITLE) },
            text = { Text(summaryText(shown)) },
            confirmButton = { TextButton(onClick = onDismiss) { Text("Done") } },
        )
    }
}

package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.DernMark
import academy.rawkode.dern.ui.text.SecretFieldState
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.theme.DernBreakpoints
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

/** Test tags of the lock screen. */
object LockTags {
    const val PASSPHRASE = "lock-passphrase"
    const val UNLOCK = "lock-unlock"
    const val DEVICE_KEY = "lock-device-key"
    const val MESSAGE = "lock-message"
}

/**
 * The lock screen with its own [LockViewModel] over [source]. Calls
 * [onUnlocked] once the keyring is open, so the root reads the status
 * again and starts a new session. [notice] says what waits for the user
 * behind the lock, never a detail of it.
 */
@Composable
fun LockRoute(
    source: UnlockSource,
    onUnlocked: () -> Unit,
    modifier: Modifier = Modifier,
    notice: String? = null,
) {
    val viewModel: LockViewModel = viewModel(factory = LockViewModel.factory(source))
    LockScreen(viewModel = viewModel, onUnlocked = onUnlocked, modifier = modifier, notice = notice)
}

/** The lock screen over [viewModel]. */
@Composable
fun LockScreen(
    viewModel: LockViewModel,
    onUnlocked: () -> Unit,
    modifier: Modifier = Modifier,
    notice: String? = null,
) {
    val state by viewModel.state.collectAsState()
    val currentOnUnlocked by rememberUpdatedState(onUnlocked)
    LaunchedEffect(viewModel) {
        viewModel.onEvent(LockEvent.Load)
        viewModel.effects.collect { effect ->
            when (effect) {
                LockEffect.Unlocked -> currentOnUnlocked()
            }
        }
    }
    LockContent(state = state, onEvent = viewModel::onEvent, modifier = modifier, notice = notice)
}

/**
 * What the lock screen draws for [state]: that Dern is locked, and at the
 * bottom, in reach of a thumb, the way in: one large button for the device
 * key, or the passphrase field and Unlock, with the last failure as Rust
 * worded it. There is deliberately no "Sign in again": an expired sign-in
 * is not a lock, and it is offered only once unlocked.
 *
 * The passphrase lives only in the [SecretTextField]'s view. Unlock reads
 * it once and clears the field before the unlock runs, so a wrong
 * passphrase leaves an empty field and the value is never held in Compose
 * or saved state.
 */
@Composable
fun LockContent(
    state: LockUiState,
    onEvent: (LockEvent) -> Unit,
    modifier: Modifier = Modifier,
    passphrase: SecretFieldState = rememberSecretFieldState(),
    notice: String? = null,
) {
    Surface(modifier = modifier.fillMaxSize()) {
        BoxWithConstraints(Modifier.safeDrawingPadding(), contentAlignment = Alignment.TopCenter) {
            Column(
                modifier = Modifier
                    .verticalScroll(rememberScrollState())
                    // The two parts stand apart where there is room, and scroll where there is none.
                    .heightIn(min = maxHeight)
                    .widthIn(max = DernBreakpoints.NarrowForm)
                    .fillMaxWidth()
                    .padding(start = 24.dp, end = 24.dp, top = maxHeight * TOP_SHARE, bottom = 32.dp),
                verticalArrangement = Arrangement.SpaceBetween,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Column(
                    verticalArrangement = Arrangement.spacedBy(18.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    DernMark()
                    Text(TITLE_TEXT, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
                }
                Column(
                    modifier = Modifier.padding(top = 32.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    if (notice != null) Callout(notice)
                    state.message?.let { FailureMessage(it) }
                    when (state.method) {
                        null -> CircularProgressIndicator()
                        UnlockMethod.DEVICE_KEY -> DeviceKeyUnlock(
                            enabled = !state.unlocking,
                            onUnlock = { onEvent(LockEvent.UnlockWithDeviceKey) },
                        )
                        UnlockMethod.PASSPHRASE -> PassphraseUnlock(state, onEvent, passphrase)
                    }
                }
            }
        }
    }
}

/** How far down the screen the mark stands, as a share of its height. */
private const val TOP_SHARE = 0.15f

@Composable
private fun DeviceKeyUnlock(enabled: Boolean, onUnlock: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    FilledIconButton(
        onClick = onUnlock,
        enabled = enabled,
        colors = IconButtonDefaults.filledIconButtonColors(
            containerColor = scheme.primaryContainer,
            contentColor = scheme.onPrimaryContainer,
        ),
        modifier = Modifier.size(84.dp).testTag(LockTags.DEVICE_KEY),
    ) {
        Icon(DernIcons.Fingerprint, contentDescription = UNLOCK_TEXT, modifier = Modifier.size(42.dp))
    }
    Text(
        DEVICE_KEY_TEXT,
        style = MaterialTheme.typography.bodyMedium,
        color = scheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
}

@Composable
private fun PassphraseUnlock(state: LockUiState, onEvent: (LockEvent) -> Unit, passphrase: SecretFieldState) {
    SecretTextField(
        state = passphrase,
        label = PASSPHRASE_LABEL,
        enabled = !state.unlocking,
        isError = state.message != null,
        modifier = Modifier.fillMaxWidth().testTag(LockTags.PASSPHRASE),
    )
    Button(
        onClick = {
            val secret = passphrase.read()
            passphrase.clear()
            onEvent(LockEvent.UnlockWithPassphrase(secret))
        },
        enabled = !state.unlocking && !passphrase.isEmpty,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag(LockTags.UNLOCK),
    ) { Text(UNLOCK_TEXT) }
}

@Composable
private fun FailureMessage(message: String) {
    Text(
        text = message,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.error,
        textAlign = TextAlign.Center,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(LockTags.MESSAGE)
            .semantics { liveRegion = LiveRegionMode.Polite },
    )
}

internal const val TITLE_TEXT = "Dern is locked"
internal const val PASSPHRASE_LABEL = "Keyring passphrase"
internal const val UNLOCK_TEXT = "Unlock"
internal const val DEVICE_KEY_TEXT = "Unlock with biometrics or screen lock"

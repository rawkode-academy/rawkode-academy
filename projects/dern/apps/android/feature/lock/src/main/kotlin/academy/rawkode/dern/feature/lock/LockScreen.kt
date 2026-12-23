package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.text.SecretFieldState
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.theme.DernBreakpoints
import academy.rawkode.dern.ui.theme.DernSpacing
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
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
import androidx.compose.ui.text.font.FontWeight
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
 * again and starts a new session.
 */
@Composable
fun LockRoute(source: UnlockSource, onUnlocked: () -> Unit, modifier: Modifier = Modifier) {
    val viewModel: LockViewModel = viewModel(factory = LockViewModel.factory(source))
    LockScreen(viewModel = viewModel, onUnlocked = onUnlocked, modifier = modifier)
}

/** The lock screen over [viewModel]. */
@Composable
fun LockScreen(viewModel: LockViewModel, onUnlocked: () -> Unit, modifier: Modifier = Modifier) {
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
    LockContent(state = state, onEvent = viewModel::onEvent, modifier = modifier)
}

/**
 * What the lock screen draws for [state]: the passphrase field and Unlock,
 * or one button for the device key, and the last failure as Rust worded
 * it. There is deliberately no "Sign in again": an expired sign-in is not a
 * lock, and it is offered only once unlocked.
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
) {
    Surface(modifier = modifier.fillMaxSize()) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .verticalScroll(rememberScrollState()),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = DernBreakpoints.NarrowForm)
                    .fillMaxWidth()
                    .padding(DernSpacing.Large),
                verticalArrangement = Arrangement.spacedBy(DernSpacing.Medium),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                LockBadge()
                Text(
                    text = TITLE_TEXT,
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = EXPLANATION_TEXT,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
                when (state.method) {
                    null -> CircularProgressIndicator()
                    UnlockMethod.DEVICE_KEY -> Button(
                        onClick = { onEvent(LockEvent.UnlockWithDeviceKey) },
                        enabled = !state.unlocking,
                        modifier = Modifier.fillMaxWidth().testTag(LockTags.DEVICE_KEY),
                    ) {
                        Icon(
                            DernIcons.Fingerprint,
                            contentDescription = null,
                            modifier = Modifier.padding(end = 8.dp).size(20.dp),
                        )
                        Text(DEVICE_KEY_TEXT)
                    }
                    UnlockMethod.PASSPHRASE -> {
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
                            modifier = Modifier.fillMaxWidth().testTag(LockTags.UNLOCK),
                        ) { Text(UNLOCK_TEXT) }
                    }
                }
                state.message?.let { message ->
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
            }
        }
    }
}

@Composable
private fun LockBadge() {
    Box(
        modifier = Modifier
            .size(80.dp)
            .background(MaterialTheme.colorScheme.primaryContainer, MaterialTheme.shapes.extraLarge),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = DernIcons.Lock,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onPrimaryContainer,
            modifier = Modifier.size(36.dp),
        )
    }
}

internal const val TITLE_TEXT = "Unlock Dern"
internal const val EXPLANATION_TEXT = "Decrypt your keyring on this device to see your vaults."
internal const val PASSPHRASE_LABEL = "Keyring passphrase"
internal const val UNLOCK_TEXT = "Unlock"
internal const val DEVICE_KEY_TEXT = "Unlock with biometrics or screen lock"

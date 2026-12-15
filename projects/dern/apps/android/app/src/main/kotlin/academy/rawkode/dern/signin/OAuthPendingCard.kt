package academy.rawkode.dern.signin

import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.ui.text.TechnicalTextField
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

/**
 * The sign-in waiting in the browser: open the page again, cancel it, or
 * paste the address the browser ended on when it could not return to Dern.
 *
 * That address carries a one-time authorization code, so its field never
 * lets the keyboard learn it, it is kept only in memory (no saved state),
 * and it is cleared as soon as it is submitted.
 */
@Composable
fun OAuthPendingCard(
    onReopen: () -> Unit,
    onCancel: () -> Unit,
    onSubmitCallback: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var callbackUrl by remember { mutableStateOf("") }
    Card(modifier = modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(TITLE_TEXT, style = MaterialTheme.typography.titleMedium)
            Text(EXPLANATION_TEXT, style = MaterialTheme.typography.bodyMedium)
            TechnicalTextField(
                value = callbackUrl,
                onValueChange = { callbackUrl = it },
                label = CALLBACK_LABEL,
                keyboardType = KeyboardType.Uri,
                noLearning = true,
                modifier = Modifier.fillMaxWidth(),
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onCancel) { Text(CANCEL_TEXT) }
                TextButton(onClick = onReopen) { Text(REOPEN_TEXT) }
                Button(
                    onClick = {
                        val submitted = callbackUrl.trim()
                        callbackUrl = ""
                        onSubmitCallback(submitted)
                    },
                    enabled = callbackUrl.isNotBlank(),
                ) { Text(SUBMIT_TEXT) }
            }
        }
    }
}

/** [OAuthPendingCard] while [state] has a pending sign-in, and nothing otherwise. */
@Composable
fun PendingSignInCard(
    state: SignInState,
    onReopen: () -> Unit,
    onCancel: () -> Unit,
    onSubmitCallback: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val pending by state.pendingSignInUrl.collectAsState()
    if (pending != null) {
        OAuthPendingCard(
            onReopen = onReopen,
            onCancel = onCancel,
            onSubmitCallback = onSubmitCallback,
            modifier = modifier,
        )
    }
}

internal const val TITLE_TEXT = "Finish signing in"
internal const val EXPLANATION_TEXT =
    "Approve the sign-in in your browser. If the browser does not return to Dern, " +
        "paste the address it ended on."
internal const val CALLBACK_LABEL = "Address from the browser"
internal const val CANCEL_TEXT = "Cancel"
internal const val REOPEN_TEXT = "Open the page again"
internal const val SUBMIT_TEXT = "Continue"

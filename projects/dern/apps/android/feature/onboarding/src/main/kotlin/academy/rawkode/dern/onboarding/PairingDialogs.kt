package academy.rawkode.dern.onboarding

import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.ui.qr.QrCode
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.window.DernAlertDialog
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** Test tags of the pairing dialogs. */
object PairingDialogTags {
    const val TICKET = "pairing-ticket-dialog"
    const val TICKET_QR = "pairing-ticket-qr"
    const val CODE = "pairing-code-dialog"
}

/**
 * The ticket this device shows while it waits for an enrolled device: a
 * QR code Rust encoded, the text behind Reveal, and Copy, which copies it
 * as a secret (marked sensitive and wiped by Rust after its expiry and on
 * lock). Tapping outside or Back does not dismiss it; "Hide" does, and the
 * pairing goes on.
 */
@Composable
fun PairingTicketDialog(
    ticket: PairingTicket,
    onCopy: () -> Unit,
    onHide: () -> Unit,
) {
    DernAlertDialog(
        onDismissRequest = {},
        dismissOnBackPress = false,
        dismissOnClickOutside = false,
        modifier = Modifier.testTag(PairingDialogTags.TICKET),
        title = { Text(TICKET_TITLE_TEXT) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(TICKET_EXPLANATION_TEXT)
                val qr = ticket.qr
                if (qr != null) {
                    QrCode(
                        matrix = qr,
                        contentDescription = TICKET_QR_DESCRIPTION,
                        modifier = Modifier
                            .widthIn(max = 280.dp)
                            .fillMaxWidth()
                            .align(Alignment.CenterHorizontally)
                            .testTag(PairingDialogTags.TICKET_QR),
                    )
                }
                SecretValueText(value = ticket.text, revealKey = ticket.text)
            }
        },
        confirmButton = { Button(onClick = onCopy) { Text(COPY_TICKET_TEXT) } },
        dismissButton = { TextButton(onClick = onHide) { Text(HIDE_TICKET_TEXT) } },
    )
}

/**
 * Asks the user to compare the pairing code with the other device's. It
 * cannot be dismissed by tapping outside or by Back: "Codes match" and
 * "Reject" are the only answers. A lock or the timeout refuses the code
 * and the dialog goes with it, because [PendingApproval] then stops being
 * current, and its window hides its content as soon as the lock lands.
 */
@Composable
fun PairingCodeDialog(approval: PendingApproval) {
    val prompt = approval.prompt
    DernAlertDialog(
        onDismissRequest = {},
        dismissOnBackPress = false,
        dismissOnClickOutside = false,
        modifier = Modifier.testTag(PairingDialogTags.CODE),
        title = { Text(CODE_TITLE_TEXT) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                val peer = prompt.peerName
                Text(if (peer == null) CODE_EXPLANATION_TEXT else codeExplanationFor(peer))
                Text(
                    text = prompt.code,
                    style = MaterialTheme.typography.headlineMedium,
                    fontFamily = FontFamily.Monospace,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { Button(onClick = approval::approve) { Text(CODES_MATCH_TEXT) } },
        dismissButton = { TextButton(onClick = approval::reject) { Text(REJECT_TEXT) } },
    )
}

internal fun codeExplanationFor(peer: String) =
    "Check that this pairing code matches the one \"$peer\" shows. Approve only if they are the same."

internal const val TICKET_TITLE_TEXT = "Pairing ticket"
internal const val TICKET_EXPLANATION_TEXT =
    "On a device that already uses Dern, open Devices & Sync, choose Add a device and scan " +
        "or paste this ticket. It holds a pairing secret: show it to no one else."
internal const val TICKET_QR_DESCRIPTION = "QR code of the pairing ticket"
internal const val COPY_TICKET_TEXT = "Copy ticket"
internal const val HIDE_TICKET_TEXT = "Hide"
internal const val CODE_TITLE_TEXT = "Approve device pairing"
internal const val CODE_EXPLANATION_TEXT =
    "Check that this pairing code matches the one your other device shows. Approve only if they are the same."
internal const val CODES_MATCH_TEXT = "Codes match"
internal const val REJECT_TEXT = "Reject"
